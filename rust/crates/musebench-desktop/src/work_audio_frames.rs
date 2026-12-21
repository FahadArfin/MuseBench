//! Use identical frame and gapless timing checks for held assets and preview/export buffers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timing {
    pub(crate) rate: u32,
    pub(crate) channels: u32,
    pub(crate) skip: usize,
    pub(crate) samples: usize,
}
impl Timing {
    pub(crate) fn duration(self) -> f64 {
        self.samples as f64 / f64::from(self.rate)
    }
}

pub(crate) fn buffered(
    bytes: &[u8],
    aac: bool,
    current: &impl Fn() -> bool,
) -> Result<Timing, String> {
    inspect(bytes.len() as u64, aac, |at, n| {
        if !current() {
            return Err("Audio inspection cancelled".into());
        }
        let at = usize::try_from(at).map_err(|_| "Source exceeds the memory limit")?;
        bytes
            .get(at..at.checked_add(n).ok_or("Invalid audio frame")?)
            .ok_or_else(|| "Truncated audio source".into())
    })
}

pub(crate) fn inspect<T: AsRef<[u8]>>(
    len: u64,
    aac: bool,
    read: impl Fn(u64, usize) -> Result<T, String>,
) -> Result<Timing, String> {
    let mut at = 0u64;
    let mut end = len;
    let first = read(0, 10.min(len as usize))?;
    let first = first.as_ref();
    if first.starts_with(b"ID3") {
        if first.len() < 10
            || !matches!(first[3], 2..=4)
            || first[6..10].iter().any(|b| b & 128 != 0)
        {
            return Err("Invalid ID3 header".into());
        }
        let n = first[6..10]
            .iter()
            .fold(0u64, |n, b| (n << 7) | u64::from(*b));
        at = 10
            + n
            + if first[3] == 4 && first[5] & 16 != 0 {
                10
            } else {
                0
            };
        if at > len || at > 16 * 1024 * 1024 {
            return Err("ID3 metadata limit exceeded".into());
        }
    }
    if !aac && len >= 128 && read(len - 128, 3)?.as_ref() == b"TAG" {
        end -= 128;
    }
    let mut samples = 0u64;
    let mut shape = None;
    let mut frames = 0;
    let mut gapless = None;
    while at < end {
        frames += 1;
        if frames > 2_000_000 || end - at < if aac { 7 } else { 4 } {
            return Err("Invalid elementary audio frames".into());
        }
        let h = read(at, if aac { 7 } else { 4 })?;
        let h = h.as_ref();
        let (bytes, rate, ch, count) = if aac {
            if h[0] != 255 || h[1] & 246 != 240 || h[2] >> 6 != 1 || h[6] & 3 != 0 {
                return Err("Only self-contained ADTS AAC-LC is supported".into());
            }
            let rates = [
                96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
            ];
            let rate = *rates
                .get(((h[2] >> 2) & 15) as usize)
                .ok_or("Invalid AAC rate")?;
            let ch = ((h[2] & 1) << 2) | (h[3] >> 6);
            let n = (((h[3] & 3) as u64) << 11) | ((h[4] as u64) << 3) | u64::from(h[5] >> 5);
            if n < if h[1] & 1 == 1 { 7 } else { 9 } {
                return Err("Invalid AAC frame size".into());
            }
            (n, rate, ch, 1024)
        } else {
            let version = (h[1] >> 3) & 3;
            let layer = (h[1] >> 1) & 3;
            let bi = (h[2] >> 4) as usize;
            let ri = ((h[2] >> 2) & 3) as usize;
            if h[0] != 255
                || h[1] & 224 != 224
                || version == 1
                || layer != 1
                || bi == 0
                || bi == 15
                || ri == 3
            {
                return Err("Only framed MPEG Layer III is supported".into());
            }
            let rate = [44100, 48000, 32000][ri]
                / if version == 3 {
                    1
                } else if version == 2 {
                    2
                } else {
                    4
                };
            let kbps = if version == 3 {
                [
                    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
                ][bi]
            } else {
                [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bi]
            };
            let n = (if version == 3 { 144000 } else { 72000 }) * kbps / rate
                + u32::from((h[2] >> 1) & 1);
            (
                u64::from(n),
                rate,
                if h[3] >> 6 == 3 { 1 } else { 2 },
                if version == 3 { 1152 } else { 576 },
            )
        };
        if !matches!(ch, 1 | 2)
            || !(8000..=192000).contains(&rate)
            || bytes > end - at
            || shape.is_some_and(|s| s != (rate, ch))
        {
            return Err("Inconsistent elementary audio stream".into());
        }
        if !aac && frames == 1 {
            let frame = read(at, bytes as usize)?;
            let frame = frame.as_ref();
            let side = if (h[1] >> 3) & 3 == 3 {
                if ch == 1 {
                    17
                } else {
                    32
                }
            } else {
                if ch == 1 {
                    9
                } else {
                    17
                }
            };
            let at = 4 + usize::from(h[1] & 1 == 0) * 2 + side;
            if !matches!(frame.get(at..at + 4), Some(b"Info" | b"Xing")) {
                return Err("MP3 requires explicit Xing/LAME gapless timing".into());
            }
            let flags = u32::from_be_bytes(
                frame
                    .get(at + 4..at + 8)
                    .ok_or("Truncated Xing flags")?
                    .try_into()
                    .unwrap(),
            );
            if flags & 1 == 0 || flags & !15 != 0 {
                return Err("Unsupported Xing timing flags".into());
            }
            let declared = u64::from(u32::from_be_bytes(
                frame
                    .get(at + 8..at + 12)
                    .ok_or("Truncated Xing frame count")?
                    .try_into()
                    .unwrap(),
            ));
            let tag = at
                + 8
                + 4
                + if flags & 2 != 0 { 4 } else { 0 }
                + if flags & 4 != 0 { 100 } else { 0 }
                + if flags & 8 != 0 { 4 } else { 0 };
            if !matches!(frame.get(tag..tag + 4), Some(b"LAME" | b"Lavc")) {
                return Err("MP3 encoder timing is unavailable".into());
            }
            let delay = frame
                .get(tag + 21..tag + 24)
                .ok_or("Truncated LAME timing")?;
            let head = (u64::from(delay[0]) << 4) | u64::from(delay[1] >> 4);
            let tail = (u64::from(delay[1] & 15) << 8) | u64::from(delay[2]);
            gapless = Some((declared, head, tail, count));
        }
        shape = Some((rate, ch));
        samples += count;
        at += bytes;
    }
    let (rate, channels) = shape.ok_or("Missing elementary audio frames")?;
    let (samples, trim) = if let Some((declared, head, tail, frame_samples)) = gapless {
        if declared + 1 != frames
            || declared
                .checked_mul(frame_samples)
                .is_none_or(|n| n <= head + tail)
        {
            return Err("MP3 frame count or encoder padding disagrees with the source".into());
        }
        // Windows emits the metadata frame and encoder delay. Its MPEG decoder already removes
        // its own synthesis preroll; the original FFmpeg demuxer omits the Xing frame entirely.
        (declared * frame_samples - head - tail, frame_samples + head)
    } else {
        (samples, 0)
    };
    let duration = samples as f64 / f64::from(rate);
    if duration <= 0. || duration > 7200. {
        return Err("Audio source duration limit exceeded".into());
    }
    Ok(Timing {
        rate,
        channels: u32::from(channels),
        skip: trim as usize,
        samples: samples as usize,
    })
}
