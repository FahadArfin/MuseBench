//! Bounded header validation of a retained file. Payloads remain on disk.
use super::super::super::container::AudioEdit;
use std::{fs::File, os::windows::fs::FileExt};
fn read(file: &File, at: u64, size: usize, current: &impl Fn() -> bool) -> Result<Vec<u8>, String> {
    if !current() || size > 16 * 1024 * 1024 {
        return Err("Waveform source read cancelled or header limit exceeded".into());
    }
    let mut out = vec![0; size];
    let mut done = 0;
    while done < size {
        if !current() {
            return Err("Waveform source read cancelled".into());
        }
        let end = (done + 32768).min(size);
        let n = file
            .seek_read(&mut out[done..end], at + done as u64)
            .map_err(|_| "Waveform source read failed")?;
        if n == 0 {
            return Err("Truncated waveform source".into());
        }
        done += n;
    }
    Ok(out)
}
pub(super) fn inspect(
    file: &File,
    len: u64,
    media: &str,
    current: &impl Fn() -> bool,
) -> Result<(f64, AudioEdit), String> {
    if len == 0
        || len > 2 * 1024 * 1024 * 1024
        || file
            .metadata()
            .map_err(|_| "Waveform source identity unavailable")?
            .len()
            != len
    {
        return Err("Invalid waveform source size".into());
    }
    match media {
        "audio/wav" => wave(file, len, current).map(|d| (d, AudioEdit::default())),
        "audio/mp4" | "video/mp4" | "video/quicktime" => iso(file, len, media, current),
        "audio/mpeg" => framed(file, len, false, current),
        "audio/aac" => framed(file, len, true, current),
        _ => Err("This managed audio format has no validated native waveform decoder".into()),
    }
}
fn wave(file: &File, len: u64, current: &impl Fn() -> bool) -> Result<f64, String> {
    let h = read(file, 0, 12, current)?;
    if &h[..4] != b"RIFF"
        || &h[8..] != b"WAVE"
        || u64::from(u32::from_le_bytes(h[4..8].try_into().unwrap())) + 8 != len
    {
        return Err("Use a complete PCM WAVE source".into());
    }
    let mut at = 12u64;
    let mut format = None;
    let mut data = None;
    let mut count = 0;
    while at < len {
        count += 1;
        if count > 4096 || len - at < 8 {
            return Err("Invalid WAVE chunk list".into());
        }
        let c = read(file, at, 8, current)?;
        let n = u64::from(u32::from_le_bytes(c[4..].try_into().unwrap()));
        let next = at
            .checked_add(8 + n + (n % 2))
            .filter(|n| *n <= len)
            .ok_or("Truncated WAVE chunk")?;
        match &c[..4] {
            b"fmt " if format.is_none() && n <= 4096 => {
                format = Some(read(file, at + 8, n as usize, current)?)
            }
            b"data" if data.is_none() => data = Some(n),
            b"fmt " | b"data" => return Err("Ambiguous WAVE stream".into()),
            _ => (),
        };
        at = next;
    }
    let f = format
        .filter(|f| f.len() >= 16)
        .ok_or("Missing WAVE format")?;
    let stride = u16::from_le_bytes(f[12..14].try_into().unwrap()) as usize;
    let n = data
        .filter(|n| *n > 0 && stride > 0 && stride <= 8 && *n % stride as u64 == 0)
        .ok_or("Invalid WAVE sample alignment")?;
    // Reuse the production PCM format validator against one inert frame; never copy the source payload.
    let mut small = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    small.extend_from_slice(&(f.len() as u32).to_le_bytes());
    small.extend_from_slice(&f);
    if f.len() % 2 == 1 {
        small.push(0);
    }
    small.extend_from_slice(b"data");
    small.extend_from_slice(&(stride as u32).to_le_bytes());
    small.extend(vec![0; stride + stride % 2]);
    let size = small.len() as u32 - 8;
    small[4..8].copy_from_slice(&size.to_le_bytes());
    let wave = super::super::super::audio::Wave::read(&small)?;
    Ok(n as f64 / stride as f64 / wave.rate as f64)
}
fn iso(
    file: &File,
    len: u64,
    media: &str,
    current: &impl Fn() -> bool,
) -> Result<(f64, AudioEdit), String> {
    let (metadata, delta) =
        super::super::super::footage::movies::iso_header_with_offset(len, |at, n| {
            read(file, at, n, current)
        })?;
    let (video, audio) = super::super::super::container::local_tracks(&metadata)?;
    if !audio || video != (media != "audio/mp4") {
        return Err("The managed movie has no compatible soundtrack".into());
    }
    let mut edit = super::super::super::container::audio_edit(&metadata)?;
    if let Some(offset) = edit.hide {
        edit.hide = Some(
            offset
                .checked_add(delta)
                .ok_or("Invalid waveform edit offset")?,
        );
    }
    Ok((super::super::super::container::duration(&metadata)?, edit))
}
fn framed(
    file: &File,
    len: u64,
    aac: bool,
    current: &impl Fn() -> bool,
) -> Result<(f64, AudioEdit), String> {
    let timing =
        super::super::super::aac::frames::inspect(len, aac, |at, n| read(file, at, n, current))?;
    Ok((
        timing.duration(),
        AudioEdit {
            trim: timing.skip as f64 / f64::from(timing.rate),
            ..Default::default()
        },
    ))
}
