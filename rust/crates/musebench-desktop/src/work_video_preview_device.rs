//! Three retained PCM blocks (60 ms) on a private WinMM output handle; no global mixer changes.
use super::{Sink, RATE};
use std::{
    cell::Cell,
    mem::size_of,
    time::{Duration, Instant},
};
use windows::{
    core::PSTR,
    Win32::Media::{Audio::*, MMTIME, TIME_SAMPLES},
};
#[repr(align(16))]
struct Header(std::cell::UnsafeCell<WAVEHDR>);
struct Block {
    header: Box<Header>,
    bytes: Vec<u8>,
    prepared: Cell<bool>,
}
// WinMM owns access to the header and PCM while prepared and queued.
// Never inspect driver-written flags from Rust. Successful unprepare is the
// synchronization boundary before the worker may replace or free either buffer.
fn release_result(code: u32) -> Result<bool, String> {
    match code {
        0 => Ok(true),
        33 => Ok(false), // WAVERR_STILLPLAYING
        _ => Err(format!("Windows audio release buffer failed ({code})")),
    }
}
impl Block {
    fn release(&self, handle: HWAVEOUT) -> Result<bool, String> {
        if !self.prepared.get() { return Ok(true); }
        // The boxed header and bytes remain stable through successful unprepare.
        let code = unsafe {
            waveOutUnprepareHeader(handle, self.header.0.get(), size_of::<WAVEHDR>() as u32)
        };
        let released = release_result(code)?;
        if released { self.prepared.set(false); }
        Ok(released)
    }
}
pub(super) struct Output {
    handle: HWAVEOUT,
    blocks: Vec<Block>,
    closed: bool,
    fault: std::cell::RefCell<Option<String>>,
}
fn checked(code: u32, action: &str) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("Windows audio {action} failed ({code})"))
    }
}
impl Output {
    pub(super) fn open() -> Result<Self, String> {
        let mut handle = HWAVEOUT::default();
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // Called on the private audio worker. WinMM consumes the format during
        // waveOutOpen; the stack format and output handle slot live through
        // that synchronous call. No callback or caller pointer is retained.
        unsafe {
            checked(
                waveOutOpen(
                    Some(&mut handle),
                    WAVE_MAPPER,
                    &format,
                    None,
                    None,
                    CALLBACK_NULL,
                ),
                "open",
            )?;
        }
        Ok(Self {
            handle,
            blocks: (0..3)
                .map(|_| Block {
                    header: Box::new(Header(std::cell::UnsafeCell::new(WAVEHDR::default()))),
                    bytes: vec![],
                    prepared: Cell::new(false),
                })
                .collect(),
            closed: false,
            fault: std::cell::RefCell::new(None),
        })
    }
    pub(super) fn close(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            unsafe {
                waveOutReset(self.handle);
            }
            for b in &mut self.blocks {
                let _ = b.release(self.handle);
            }
            if self.blocks.iter().all(|b| !b.prepared.get()) && unsafe { waveOutClose(self.handle) } == 0
            {
                self.closed = true;
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // The driver may still reference these buffers. Retain them until
        // process exit rather than freeing memory beneath the driver. The
        // caller receives CleanupUnconfirmed and must fence further previews.
        // The retry deadline cannot interrupt an individual WinMM call.
        for b in self.blocks.drain(..) {
            std::mem::forget(b);
        }
        self.closed = true;
        Err("Windows did not confirm audio buffer/device cleanup; reopen the application before another audio preview".into())
    }
}
impl Sink for Output {
    fn close(&mut self) -> Result<(), String> {
        Output::close(self)
    }
    fn ready(&mut self) -> Result<bool, String> {
        for block in &self.blocks {
            if block.release(self.handle)? { return Ok(true); }
        }
        Ok(false)
    }
    fn submit(&mut self, pcm: Vec<u8>) -> Result<(), String> {
        if pcm.is_empty() || pcm.len() > RATE / 50 * 4 || pcm.len() % 4 != 0 {
            return Err("Invalid audio preview block".into());
        }
        let mut available = None;
        for block in &mut self.blocks {
            if block.release(self.handle)? {
                available = Some(block);
                break;
            }
        }
        let b = available.ok_or("Audio queue is full")?;
        unsafe {
            b.bytes = pcm;
            *b.header.0.get() = WAVEHDR {
                lpData: PSTR(b.bytes.as_mut_ptr()),
                dwBufferLength: b.bytes.len() as u32,
                ..Default::default()
            };
            checked(
                waveOutPrepareHeader(self.handle, b.header.0.get(), size_of::<WAVEHDR>() as u32),
                "prepare buffer",
            )?;
            b.prepared.set(true);
            checked(
                waveOutWrite(self.handle, b.header.0.get(), size_of::<WAVEHDR>() as u32),
                "queue buffer",
            )?;
        }
        Ok(())
    }
    fn position(&mut self) -> Result<u64, String> {
        if let Some(error) = self.fault.borrow_mut().take() { return Err(error); }
        // The worker owns this stack output for the synchronous call; WinMM
        // writes the selected union member before returning.
        let mut position = MMTIME {
            wType: TIME_SAMPLES,
            ..Default::default()
        };
        unsafe {
            checked(
                waveOutGetPosition(self.handle, &mut position, size_of::<MMTIME>() as u32),
                "read position",
            )?;
            if position.wType != TIME_SAMPLES {
                return Err("Audio device cannot report an exact sample position".into());
            }
            Ok(u64::from(position.u.sample))
        }
    }
    fn empty(&self) -> bool {
        // Sink::empty cannot return an error. Preserve it for the next position
        // poll so a driver failure cannot be mistaken for completed playback.
        for block in &self.blocks {
            match block.release(self.handle) {
                Ok(true) => (),
                Ok(false) => return false,
                Err(error) => {
                    *self.fault.borrow_mut() = Some(error);
                    return false;
                }
            }
        }
        true
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod release_tests {
    use super::release_result;
    #[::core::prelude::v1::test]
    fn only_confirmed_unprepare_releases_pcm() {
        assert_eq!(release_result(0), Ok(true));
        assert_eq!(release_result(33), Ok(false));
        assert!(release_result(5).is_err());
    }
}
