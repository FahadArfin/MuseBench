//! Import only PCM samples. Never pass a user-supplied RIFF header to PlaySound.
use std::{fs::File, io::Read, path::Path, sync::Arc};

pub(super) fn load(path: &Path) -> Option<Arc<[u8]>> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    if !path.extension()?.eq_ignore_ascii_case("wav") {
        return None;
    }
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<Arc<[u8]>> {
    fn word(v: &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(v.get(..4)?.try_into().ok()?))
    }
    if bytes.get(..4)? != b"RIFF"
        || bytes.get(8..12)? != b"WAVE"
        || word(&bytes[4..])? as usize != bytes.len() - 8
    {
        return None;
    }
    let mut chunks = &bytes[12..];
    let (mut format, mut data) = (None, None);
    while !chunks.is_empty() {
        let header = chunks.get(..8)?;
        let size = word(&header[4..])? as usize;
        let body = chunks.get(8..)?.get(..size)?;
        match &header[..4] {
            b"fmt " if format.is_none() => format = Some(body),
            b"data" if data.is_none() => data = Some(body),
            b"fmt " | b"data" => return None,
            _ => {}
        }
        chunks = chunks.get(8 + size + (size % 2)..)?;
    }
    let fmt = format?.get(..16)?;
    let data = data?;
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]) as usize;
    let rate = word(&fmt[4..])? as usize;
    let stride = channels * 2;
    if fmt[..2] != [1, 0]
        || fmt[14..] != [16, 0]
        || !(1..=2).contains(&channels)
        || !(8000..=96000).contains(&rate)
        || word(&fmt[8..])? as usize != rate * stride
        || fmt[12..14] != (stride as u16).to_le_bytes()
        || data.len() % stride != 0
    {
        return None;
    }
    let frames = data.len() / stride;
    if frames == 0 || frames > 3 * rate {
        return None;
    }
    let sample = |n: usize| {
        let start = n * stride;
        data[start..start + stride]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as i32)
            .sum::<i32>()
            / channels as i32
    };
    let count = frames * 24000 / rate;
    if count == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(count * 2);
    for i in 0..count {
        let first = i * rate / 24000;
        let last = ((i + 1) * rate / 24000).max(first + 1);
        let avg = (first..last).map(sample).sum::<i32>() / (last - first) as i32;
        out.extend_from_slice(&(avg as i16).to_le_bytes());
    }
    Some(out.into())
}

#[test]
fn stereo_import_is_bounded_and_discards_invalid_audio() {
    fn stereo(frames: usize) -> Vec<u8> {
        let size = (frames * 4) as u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 2, 0]);
        wav.extend(48000u32.to_le_bytes());
        wav.extend(192000u32.to_le_bytes());
        wav.extend([4, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend(size.to_le_bytes());
        wav.extend([10, 0, 30, 0].repeat(frames));
        wav
    }
    let mut wav = stereo(4);
    assert_eq!(&*decode(&wav).unwrap(), &[20, 0, 20, 0]);
    assert!(decode(&stereo(144001)).is_none());
    assert!(decode(&wav[..47]).is_none());
    wav[20] = 3;
    assert!(decode(&wav).is_none());
}
