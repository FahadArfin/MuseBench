//! Validate the self-contained ISO movie tracks before Windows opens a managed source.
#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: &'a [u8],
    bytes: &'a [u8],
}
fn atoms(mut input: &[u8]) -> Result<Vec<Atom<'_>>, &'static str> {
    let mut out = Vec::new();
    while !input.is_empty() {
        if input.len() < 8 || out.len() >= 4096 {
            return Err("Invalid or oversized MP4 atom list");
        }
        let size = u32::from_be_bytes(input[..4].try_into().unwrap());
        let (header, length) = match size {
            0 => (8, input.len()),
            1 => {
                let wide = input.get(8..16).ok_or("Truncated extended MP4 atom")?;
                (
                    16,
                    usize::try_from(u64::from_be_bytes(wide.try_into().unwrap()))
                        .map_err(|_| "Oversized MP4 atom")?,
                )
            }
            _ => (8, size as usize),
        };
        if length < header || length > input.len() {
            return Err("Truncated MP4 atom");
        }
        out.push(Atom {
            kind: &input[4..8],
            bytes: &input[header..length],
        });
        input = &input[length..];
    }
    Ok(out)
}
fn one<'a>(list: &[Atom<'a>], kind: &[u8]) -> Result<&'a [u8], &'static str> {
    let mut matches = list.iter().filter(|atom| atom.kind == kind);
    let row = matches
        .next()
        .ok_or("Missing required MP4 track structure")?;
    if matches.next().is_some() {
        return Err("Ambiguous MP4 track structure");
    }
    Ok(row.bytes)
}
/// The ISO movie header stores presentation duration in the movie timescale
/// after track edits. Zero, indefinite, or out-of-range headers are unsupported.
pub(super) fn duration(bytes: &[u8]) -> Result<f64, &'static str> {
    let root = atoms(bytes)?;
    let movie = atoms(one(&root, b"moov")?)?;
    let header = one(&movie, b"mvhd")?;
    let word = |at| {
        header
            .get(at..at + 4)
            .map(|x| u32::from_be_bytes(x.try_into().unwrap()))
            .ok_or("Truncated movie timescale")
    };
    let (scale, ticks) = match header.first() {
        Some(0) => {
            let units = word(16)?;
            if units == u32::MAX {
                return Err("Indefinite movie duration");
            }
            (word(12)?, u64::from(units))
        }
        Some(1) => {
            let units = u64::from_be_bytes(
                header
                    .get(24..32)
                    .ok_or("Truncated movie duration")?
                    .try_into()
                    .unwrap(),
            );
            if units == u64::MAX {
                return Err("Indefinite movie duration");
            }
            (word(20)?, units)
        }
        _ => return Err("Unsupported movie header"),
    };
    if scale == 0 || ticks == 0 || ticks > u64::from(scale) * 7200 {
        return Err("Invalid or oversized original movie duration");
    }
    let micros = (u128::from(ticks) * 1_000_000 + u128::from(scale) / 2) / u128::from(scale);
    Ok(micros as f64 / 1_000_000.)
}
pub(super) fn local_tracks(bytes: &[u8]) -> Result<(bool, bool), &'static str> {
    let root = atoms(bytes)?;
    if root.first().map(|a| a.kind) != Some(b"ftyp")
        || !root.iter().any(|a| a.kind == b"mdat")
        || root.iter().any(|a| {
            !matches!(
                a.kind,
                b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"
            )
        })
    {
        if root.iter().any(|a| a.kind == b"moof") {
            return Err("Fragmented MP4 is unsupported. Export a self-contained, unfragmented H.264/AAC MP4 and try again");
        }
        return Err("Use a self-contained, unfragmented H.264/AAC MP4");
    }
    let movie = atoms(one(&root, b"moov")?)?;
    if movie
        .iter()
        .any(|a| matches!(a.kind, b"rmra" | b"mvex" | b"iods"))
    {
        return Err("Referenced or fragmented MP4 is unsupported. Export a self-contained, unfragmented H.264/AAC MP4 and try again");
    }
    let mut video = false;
    let mut audio = false;
    for track in movie.iter().filter(|a| a.kind == b"trak") {
        let tracks = atoms(track.bytes)?;
        let media = atoms(one(&tracks, b"mdia")?)?;
        let kind = one(&media, b"hdlr")?
            .get(8..12)
            .ok_or("Invalid MP4 track handler")?;
        let media_info = atoms(one(&media, b"minf")?)?;
        let data_info = atoms(one(&media_info, b"dinf")?)?;
        let references = one(&data_info, b"dref")?;
        if references.get(..8) != Some(&[0, 0, 0, 0, 0, 0, 0, 1]) {
            return Err("Use an MP4 with self-contained data references");
        }
        let entries = atoms(&references[8..])?;
        if entries.len() != 1 || entries[0].kind != b"url " || entries[0].bytes != [0, 0, 0, 1] {
            return Err("External MP4 media references are unsupported. Export a self-contained H.264/AAC MP4 and try again");
        }
        let sample_table = atoms(one(&media_info, b"stbl")?)?;
        let sample_descriptions = one(&sample_table, b"stsd")?;
        if sample_descriptions.get(..8) != Some(&[0, 0, 0, 0, 0, 0, 0, 1]) {
            return Err("Only one codec per MP4 track is supported");
        }
        let samples = atoms(&sample_descriptions[8..])?;
        if samples.len() != 1 || samples[0].bytes.get(6..8) != Some(&[0, 1]) {
            return Err("MP4 samples must refer to the local track");
        }
        match (kind, samples[0].kind) {
            (b"vide", b"avc1" | b"avc3") if !video => video = true,
            (b"soun", b"mp4a") if !audio => audio = true,
            _ => {
                return Err(
                    "Use an MP4 containing one H.264 video track and up to one AAC audio track",
                );
            }
        }
    }
    if !video && !audio {
        return Err("Missing MP4 media tracks");
    }
    Ok((video, audio))
}

/// Read the ISO display matrices *after* local_tracks has admitted one local
/// AVC sample description. Pixel storage is still in coded (NV12) order.
/// A video layer is centered on its own bounds before timeline placement, so
/// the matrix origin doesn't become a second user translation.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Rotation {
    None = 0,
    Right = 90,
    Half = 180,
    Left = 270,
}

fn quarter_turn(header: &[u8], matrix_offset: usize) -> Result<u32, &'static str> {
    // Version 1 uses wider creation/modification timestamps and duration.
    let at = match header.first() {
        Some(0) => matrix_offset,
        Some(1) => matrix_offset + 12,
        _ => return Err("Unsupported MP4 display header"),
    };
    let bytes = header.get(at..at + 36).ok_or("Incomplete MP4 display matrix")?;
    let mut matrix = [0i32; 9];
    for (slot, word) in matrix.iter_mut().zip(bytes.chunks_exact(4)) {
        *slot = i32::from_be_bytes(word.try_into().map_err(|_| "Invalid MP4 display matrix")?);
    }
    // a, b, c and d are signed 16.16, the perspective column is 2.30.
    // Only orthogonal, unit-scale quarter turns can use the lossless path.
    match matrix {
        [65536, 0, 0, 0, 65536, 0, _, _, 0x40000000] => Ok(0),
        [0, 65536, 0, -65536, 0, 0, _, _, 0x40000000] => Ok(1),
        [-65536, 0, 0, 0, -65536, 0, _, _, 0x40000000] => Ok(2),
        [0, -65536, 0, 65536, 0, 0, _, _, 0x40000000] => Ok(3),
        _ => Err("Use a movie with a standard 0°, 90°, 180° or 270° display rotation."),
    }
}

pub(super) fn video_display(bytes: &[u8]) -> Result<(Rotation, Option<(u32, u32)>), &'static str> {
    let root = atoms(bytes)?;
    let movie = atoms(one(&root, b"moov")?)?;
    let global = quarter_turn(one(&movie, b"mvhd")?, 36)?;
    for track in movie.iter().filter(|a| a.kind == b"trak") {
        let children = atoms(track.bytes)?;
        let media = atoms(one(&children, b"mdia")?)?;
        if one(&media, b"hdlr")?.get(8..12) != Some(b"vide") { continue; }
        let local = quarter_turn(one(&children, b"tkhd")?, 40)?;
        let rotation = match (global + local) % 4 {
            0 => Rotation::None,
            1 => Rotation::Right,
            2 => Rotation::Half,
            _ => Rotation::Left,
        };
        if rotation == Rotation::None { return Ok((rotation, None)); }
        // For a rotated track, confirm that Windows provides the coded
        // dimensions, rather than a frame already turned to display size.
        let info = atoms(one(&media, b"minf")?)?;
        let table = atoms(one(&info, b"stbl")?)?;
        let description = one(&table, b"stsd")?;
        let samples = atoms(description.get(8..).ok_or("Missing AVC sample description")?)?;
        let sample = samples.first().filter(|a| samples.len() == 1 && matches!(a.kind, b"avc1" | b"avc3"))
            .ok_or("Missing local AVC video sample")?;
        let size = sample.bytes.get(24..28).ok_or("Missing AVC video dimensions")?;
        let width = u16::from_be_bytes([size[0], size[1]]);
        let height = u16::from_be_bytes([size[2], size[3]]);
        return Ok((rotation, Some((u32::from(width), u32::from(height)))));
    }
    Err("Missing movie display track")
}

/// ISO empty edits are measured on the movie clock. Encoder priming uses
/// the track clock, so a gap and a trim must never cancel one another.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct AudioEdit {
    pub(super) gap: f64,
    pub(super) trim: f64,
    // Offset of the audio edts type in the validated metadata, translated
    // to an absolute file offset by readers of compacted movie headers.
    pub(super) hide: Option<u64>,
    pub(super) list: Vec<(u64, Option<u64>)>,
    pub(super) movie_scale: u32,
    pub(super) media_scale: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AudioSpan {
    pub(super) start: usize,
    pub(super) source: Option<usize>,
    pub(super) len: usize,
}

impl AudioEdit {
    pub(super) fn frames(&self, rate: u32) -> (usize, usize) {
        let frames = |seconds: f64| (seconds * f64::from(rate)).round() as usize;
        (frames(self.gap), frames(self.trim))
    }

    pub(super) fn spans(&self, rate: u32) -> Result<Vec<AudioSpan>, &'static str> {
        let to_frames = |ticks: u64, scale: u32| {
            if scale == 0 || rate == 0 { return Err("Invalid audio clock"); }
            let scaled = u128::from(ticks) * u128::from(rate) + u128::from(scale / 2);
            usize::try_from(scaled / u128::from(scale)).map_err(|_| "Audio clock overflow")
        };
        let mut spans = Vec::with_capacity(self.list.len());
        let mut start = 0;
        // Round endpoints, not individual lengths. Otherwise consecutive
        // short edits can drift by half a sample per boundary.
        for &(end, time) in &self.list {
            let stop = to_frames(end, self.movie_scale)?;
            let source = time.map(|t| to_frames(t, self.media_scale)).transpose()?;
            if stop > start {
                spans.push(AudioSpan { start, source, len: stop - start });
            }
            start = stop;
        }
        if !self.list.is_empty() && !spans.iter().any(|span| span.source.is_some()) {
            return Err("No audible audio edit at this sample rate");
        }
        Ok(spans)
    }
}

fn time_scale(header: &[u8]) -> Result<u32, &'static str> {
    let offset = match header.first() {
        Some(0) => 12,
        Some(1) => 20,
        _ => return Err("Invalid edit timescale"),
    };
    let scale = u32::from_be_bytes(header.get(offset..offset + 4)
        .ok_or("Truncated edit timescale")?.try_into().unwrap());
    if scale == 0 { return Err("Invalid edit timescale"); }
    Ok(scale)
}

pub(super) fn audio_edit(bytes: &[u8]) -> Result<AudioEdit, &'static str> {
    let root = atoms(bytes)?;
    let movie = atoms(one(&root, b"moov")?)?;
    for track in movie.iter().filter(|a| a.kind == b"trak") {
        let children = atoms(track.bytes)?;
        let media = atoms(one(&children, b"mdia")?)?;
        if one(&media, b"hdlr")?.get(8..12) != Some(b"soun") { continue; }
        if !children.iter().any(|a| a.kind == b"edts") { return Ok(AudioEdit::default()); }
        let edits = atoms(one(&children, b"edts")?)?;
        let list = one(&edits, b"elst")?;
        let width = match list.first() {
            Some(0) => 12,
            Some(1) => 20,
            _ => return Err("Unsupported audio edit list"),
        };
        let count = match list.get(1..8) {
            Some([0, 0, 0, 0, 0, 0, n @ 1..=64]) => *n as usize,
            _ => return Err("Unsupported audio edit list"),
        };
        if list.len() != 8 + count * width { return Err("Unsupported audio edit list"); }
        let entry = |index: usize| -> Result<(u64, i64), &'static str> {
            let at = 8 + index * width;
            let data = &list[at..at + width];
            if data[width - 4..] != [0, 1, 0, 0] { return Err("Unsupported audio edit timing"); }
            Ok(if width == 12 {
                (u64::from(u32::from_be_bytes(data[..4].try_into().unwrap())),
                 i64::from(i32::from_be_bytes(data[4..8].try_into().unwrap())))
            } else {
                (u64::from_be_bytes(data[..8].try_into().unwrap()),
                 i64::from_be_bytes(data[8..16].try_into().unwrap()))
            })
        };
        let media_header = one(&media, b"mdhd")?;
        let scale = time_scale(media_header)?;
        let media_ticks = if media_header[0] == 0 {
            u64::from(u32::from_be_bytes(media_header.get(16..20)
                .ok_or("Truncated audio track duration")?.try_into().unwrap()))
        } else {
            u64::from_be_bytes(media_header.get(24..32)
                .ok_or("Truncated audio track duration")?.try_into().unwrap())
        };
        let clock = time_scale(one(&movie, b"mvhd")?)?;
        let max_ticks = (duration(bytes)? * f64::from(clock)).round() as u64;
        let mut elapsed = 0u64;
        let mut first = None;
        let mut timeline = Vec::with_capacity(count);
        for index in 0..count {
            let (length, time) = entry(index)?;
            if length == 0 || time < -1 { return Err("Unsupported audio edit timing"); }
            let start = elapsed;
            elapsed = elapsed.checked_add(length).ok_or("Invalid audio edit duration")?;
            if elapsed > max_ticks + 1 { return Err("Invalid audio edit duration"); }
            let source = if time == -1 {
                if first.is_none() && elapsed > u64::from(clock) * 600 {
                    return Err("Invalid audio edit duration");
                }
                None
            } else {
                let time = time as u64;
                if first.is_none() && time > u64::from(scale) * 600 {
                    return Err("Audio trim limit exceeded");
                }
                // One movie tick of tolerance covers rounded track ends.
                let available = media_ticks.checked_sub(time).ok_or("Audio edit outside track")?;
                if available == 0 || time > u64::from(scale) * 7200
                    || u128::from(length - 1) * u128::from(scale) > u128::from(available) * u128::from(clock)
                { return Err("Audio edit outside track"); }
                first.get_or_insert((start, time));
                Some(time)
            };
            timeline.push((elapsed, source));
        }
        let (gap, trim) = first.ok_or("Unsupported audio edit timing")?;
        let tag = children.iter().find(|a| a.kind == b"edts").ok_or("Missing audio edits")?.kind;
        let offset = (tag.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize)
            .ok_or("Invalid audio edit offset")?;
        return Ok(AudioEdit {
            gap: gap as f64 / f64::from(clock),
            trim: trim as f64 / f64::from(scale),
            hide: Some(offset as u64), list: timeline, movie_scale: clock, media_scale: scale,
        });
    }
    Err("Missing audio track")
}

#[cfg(test)]
fn audio_trim_head(bytes: &[u8]) -> Result<f64, &'static str> {
    Ok(audio_edit(bytes)?.trim)
}

#[cfg(test)]
mod admission_error_tests {
    use super::local_tracks;

    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn fragmented_root_explains_how_to_export() {
        let mut input = atom(b"ftyp", &[]);
        input.extend(atom(b"moof", &[]));
        input.extend(atom(b"mdat", &[]));
        assert_eq!(local_tracks(&input), Err("Fragmented MP4 is unsupported. Export a self-contained, unfragmented H.264/AAC MP4 and try again"));
    }

    #[test]
    fn external_reference_explains_how_to_export() {
        let mut dref = vec![0, 0, 0, 0, 0, 0, 0, 1];
        dref.extend(atom(b"url ", &[0, 0, 0, 0]));
        let dinf = atom(b"dinf", &atom(b"dref", &dref));
        let minf = atom(b"minf", &dinf);
        let mut mdia = atom(b"hdlr", &[0; 12]);
        mdia.extend(minf);
        let trak = atom(b"trak", &atom(b"mdia", &mdia));
        let mut input = atom(b"ftyp", &[]);
        input.extend(atom(b"moov", &trak));
        input.extend(atom(b"mdat", &[]));
        assert_eq!(local_tracks(&input), Err("External MP4 media references are unsupported. Export a self-contained H.264/AAC MP4 and try again"));
    }
}


/// Consume encoder priming across decoder buffers without dropping channel fragments.
/// Counts are PCM frames, regardless of the number of channels.
pub(super) fn consume_audio_priming(remaining: &mut usize, frames: usize) -> usize {
    let omit = (*remaining).min(frames);
    *remaining -= omit;
    omit
}

#[cfg(test)]
mod audio_edit_timeline_tests {
    use super::{audio_edit, audio_trim_head, consume_audio_priming, AudioSpan};

    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(body);
        bytes
    }

    // Build the same ISO structures consumed by audio_trim_head, without
    // depending on an installed encoder or external media.
    fn movie(version: u8, edits: &[(i64, [u8; 4])]) -> Vec<u8> {
        let mut handler = vec![0; 8];
        handler.extend_from_slice(b"soun");
        let mut header = vec![0; 20];
        header[12..16].copy_from_slice(&48_000u32.to_be_bytes());
        header[16..20].copy_from_slice(&96_000u32.to_be_bytes());
        let mut media = atom(b"hdlr", &handler);
        media.extend(atom(b"mdhd", &header));
        let mut list = vec![version, 0, 0, 0];
        list.extend_from_slice(&(edits.len() as u32).to_be_bytes());
        for (time, rate) in edits {
            if version == 1 {
                list.extend_from_slice(&48_000u64.to_be_bytes());
                list.extend_from_slice(&time.to_be_bytes());
            } else {
                list.extend_from_slice(&48_000u32.to_be_bytes());
                list.extend_from_slice(&(*time as i32).to_be_bytes());
            }
            list.extend_from_slice(rate);
        }
        let mut track = atom(b"mdia", &media);
        track.extend(atom(b"edts", &atom(b"elst", &list)));
        let mut clock = vec![0; 20];
        clock[12..16].copy_from_slice(&96_000u32.to_be_bytes());
        clock[16..20].copy_from_slice(&96_000u32.to_be_bytes());
        let mut body = atom(b"mvhd", &clock);
        body.extend(atom(b"trak", &track));
        atom(b"moov", &body)
    }

    const NORMAL: [u8; 4] = [0, 1, 0, 0];

    #[::core::prelude::v1::test]
    fn audio_edit_rounds_repeated_ranges_on_the_presentation_clock() {
        for version in [0, 1] {
            let bytes = movie(version, &[(1024, NORMAL), (1024, NORMAL)]);
            let spans = audio_edit(&bytes).unwrap().spans(44_101).unwrap();
            assert_eq!(spans, [
                AudioSpan { start: 0, source: Some(941), len: 22_051 },
                AudioSpan { start: 22_051, source: Some(941), len: 22_050 },
            ]);
        }
    }

    #[::core::prelude::v1::test]
    fn audio_edit_lists_reject_ambiguous_or_non_normal_timing() {
        assert!(audio_edit(&movie(0, &[(0, NORMAL), (1024, NORMAL)])).is_ok());
        assert!(audio_edit(&movie(0, &[(0, NORMAL), (-2, NORMAL)])).is_err());
        assert!(audio_edit(&movie(0, &[(0, NORMAL), (95_999, NORMAL)])).is_err());
        for version in [0, 1] {
            assert_eq!(audio_trim_head(&movie(version, &[(-1, NORMAL)])),
                Err("Unsupported audio edit timing"));
            assert_eq!(audio_trim_head(&movie(version, &[(0, [0, 2, 0, 0])])),
                Err("Unsupported audio edit timing"));
            assert_eq!(audio_trim_head(&movie(version, &[(48_000 * 601, NORMAL)])),
                Err("Audio trim limit exceeded"));
        }
    }

    #[::core::prelude::v1::test]
    fn leading_empty_edit_and_priming_use_independent_clocks() {
        for version in [0, 1] {
            let input = movie(version, &[(-1, NORMAL), (1024, NORMAL)]);
            assert_eq!(audio_edit(&input).unwrap().frames(48_000), (24_000, 1024));
            assert_eq!(audio_edit(&input).unwrap().frames(24_000), (12_000, 512));
            assert!(audio_edit(&movie(version, &[(-1, NORMAL), (-1, NORMAL)])).is_err());
            assert!(audio_edit(&movie(version, &[(-1, NORMAL), (0, NORMAL), (1, NORMAL)])).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn audio_edit_priming_aligns_waveform_across_pcm_buffers() {
        for version in [0, 1] {
            let seconds = audio_trim_head(&movie(version, &[(1024, NORMAL)])).unwrap();
            assert_eq!((seconds * 48_000.0).round() as usize, 1024);
            let mut skip = (seconds * 48_000.0).round() as usize;
            // A synthetic impulse at presentation frame zero follows priming.
            // Exercise the same frame consumption used by waveform decoding.
            let decoded: Vec<i32> = (0..2048).map(|i| if i == 1024 { 1 } else { 0 }).collect();
            let mut presented = Vec::new();
            for buffer in decoded.chunks(700) {
                let omit = consume_audio_priming(&mut skip, buffer.len());
                presented.extend_from_slice(&buffer[omit..]);
            }
            assert_eq!(skip, 0);
            assert_eq!(presented.len(), 1024);
            assert_eq!(presented[0], 1);
            assert_eq!(presented.iter().sum::<i32>(), 1);
        }
    }
}
