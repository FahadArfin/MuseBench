//! Validate a finite, self-contained Matroska/WebM snapshot before native decode.
//! EBML positions are checked against parsed boundaries, never followed as input.
//! Only the fixed nesting below is admitted. No attachments, linked segments,
//! chapters, transforms, external tracks, codec lookups or content encodings.

#[derive(Clone, Copy)]
pub(super) struct Movie {
    pub(super) webm: bool,
    pub(super) video: &'static str,
    pub(super) audio: Option<&'static str>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) duration: f64,
    pub(super) audio_rate: u32,
    pub(super) audio_channels: u32,
    pub(super) tick_seconds: f64,
    pub(super) video_start: f64,
    pub(super) audio_start: f64,
    pub(super) audio_delay: f64,
    pub(super) audio_packets: usize,
    pub(super) opus_end: Option<f64>,
    // First block's playable length and second block's coded timestamp.
    pub(super) opus_transition: Option<(usize, f64)>,
    pub(super) opus_frames: usize,
    pub(super) opus_padding: usize,
}

type Checked<T> = Result<T, &'static str>;
const BAD: &str = "Malformed or unsupported Matroska/WebM structure";
const TRACK: &str = "Use one local VP8, VP9 or Matroska H.264 track with optional mono or stereo Vorbis or Opus";
const CLOCK: &str = "Missing or unsupported Matroska timing";
const LIMIT: &str = "Matroska file exceeds the local decode limits";
const FRAME: &str = "Invalid Matroska block or packet";
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER: u32 = 0x1F43_B675;
const SEEK: u32 = 0x114D_9B74;
const CUES: u32 = 0x1C53_BB6B;
const TAGS: u32 = 0x1254_C367;
const MIB: usize = 1024 * 1024;

fn take<'a>(input: &mut &'a [u8], n: usize) -> Checked<&'a [u8]> {
    let (head, rest) = input.split_at_checked(n).ok_or(BAD)?;
    *input = rest;
    Ok(head)
}
fn byte(input: &mut &[u8]) -> Checked<u8> {
    Ok(take(input, 1)?[0])
}
fn uint(data: &[u8]) -> Checked<u64> {
    if !(1..=8).contains(&data.len()) { return Err(BAD); }
    Ok(data.iter().fold(0, |v, &b| (v << 8) | u64::from(b)))
}
fn real(data: &[u8]) -> Checked<f64> {
    let value = match data.len() {
        4 => f64::from(f32::from_be_bytes(data.try_into().map_err(|_| BAD)?)),
        8 => f64::from_be_bytes(data.try_into().map_err(|_| BAD)?),
        _ => return Err(BAD),
    };
    if !value.is_finite() { return Err(BAD); }
    Ok(value)
}
fn text(data: &[u8]) -> Checked<&str> {
    if data.len() > 4096 { return Err(LIMIT); }
    // EBML permits trailing zero padding in text, including fixed-width
    // duration tags. Embedded controls and padded codec IDs remain invalid.
    let s = std::str::from_utf8(data).map_err(|_| BAD)?.trim_end_matches('\0');
    if s.chars().any(char::is_control) || s.contains("://") || s.contains("\\\\")
        || s.to_ascii_lowercase().contains("file:") {
        return Err(BAD);
    }
    Ok(s)
}

// Element IDs retain the marker. Sizes and block integers discard it. Reject
// every unknown-length representation so the same bytes cannot be reparented.
fn vint(input: &mut &[u8], id: bool) -> Checked<(u64, usize)> {
    let width = input.first().ok_or(BAD)?.leading_zeros() as usize + 1;
    if width > (if id { 4 } else { 8 }) { return Err(BAD); }
    let raw = uint(take(input, width)?)?;
    let mask = (1u64 << (7 * width)) - 1;
    if raw & mask == mask { return Err(BAD); }
    Ok((if id { raw } else { raw & mask }, width))
}

#[derive(Clone, Copy)]
struct Element<'a> {
    id: u32,
    at: usize,
    end: usize,
    data: &'a [u8],
}

fn element<'a>(rest: &mut &'a [u8], parent_len: usize) -> Checked<Element<'a>> {
    let at = parent_len - rest.len();
    let id = vint(rest, true)?.0 as u32;
    let len = usize::try_from(vint(rest, false)?.0).map_err(|_| BAD)?;
    let data = take(rest, len)?;
    Ok(Element { id, at, end: parent_len - rest.len(), data })
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut v = i as u32;
        let mut n = 0;
        while n < 8 {
            v = (v >> 1) ^ if v & 1 != 0 { 0xedb8_8320 } else { 0 };
            n += 1;
        }
        table[i] = v;
        i += 1;
    }
    table
}
fn checksum(bytes: &[u8]) -> [u8; 4] {
    const TABLE: [u32; 256] = crc_table();
    let mut v = !0u32;
    for &b in bytes {
        v = (v >> 8) ^ TABLE[(v as u8 ^ b) as usize];
    }
    (!v).to_le_bytes()
}

struct Fields<'a>(Vec<Element<'a>>);
impl<'a> Fields<'a> {
    fn get(&self, id: u32) -> Option<&'a [u8]> {
        self.0.iter().find(|e| e.id == id).map(|e| e.data)
    }
    fn need(&self, id: u32) -> Checked<&'a [u8]> { self.get(id).ok_or(BAD) }
    fn num(&self, id: u32, default: u64) -> Checked<u64> {
        self.get(id).map_or(Ok(default), uint)
    }
    fn strings(&self, ids: &[u32]) -> Checked<()> {
        for &id in ids {
            if let Some(s) = self.get(id) { text(s)?; }
        }
        Ok(())
    }
}
fn fields<'a>(
    data: &'a [u8], unique: &[u32], repeat: &[u32], limit: usize, budget: &mut usize,
) -> Checked<Fields<'a>> {
    let mut rest = data;
    let mut seen = 0u64;
    let mut items = Vec::new();
    while !rest.is_empty() {
        *budget = budget.checked_sub(1).ok_or(LIMIT)?;
        let e = element(&mut rest, data.len())?;
        if e.id == 0xEC { continue; } // Void
        if e.id == 0xBF {
            if e.at != 0 || e.data.len() != 4 || e.data != checksum(rest) { return Err(BAD); }
            continue;
        }
        if items.len() >= limit { return Err(LIMIT); }
        if let Some(i) = unique.iter().position(|&id| id == e.id) {
            let bit = 1u64 << i;
            if seen & bit != 0 { return Err(BAD); }
            seen |= bit;
        } else if !repeat.contains(&e.id) {
            return Err(BAD);
        }
        items.push(e);
    }
    Ok(Fields(items))
}

fn document(data: &[u8], budget: &mut usize) -> Checked<bool> {
    if data.len() > 4096 { return Err(LIMIT); }
    let f = fields(data, &[0x4286, 0x42F7, 0x42F2, 0x42F3, 0x4282, 0x4287, 0x4285], &[], 7, budget)?;
    let version = f.num(0x4287, 1)?;
    if f.num(0x4286, 1)? != 1 || f.num(0x42F7, 1)? != 1
        || f.num(0x42F2, 4)? != 4 || f.num(0x42F3, 8)? != 8
        || !(1..=4).contains(&version) || !(1..=version).contains(&f.num(0x4285, 1)?) {
        return Err(BAD);
    }
    match f.need(0x4282)? {
        b"webm" => Ok(true),
        b"matroska" => Ok(false),
        _ => Err(BAD),
    }
}

#[derive(Clone, Copy)]
struct Clock { tick: f64, duration: f64, ticks: u64 }

fn info(data: &[u8], budget: &mut usize) -> Checked<Clock> {
    if data.len() > MIB { return Err(LIMIT); }
    let f = fields(data, &[0x73A4, 0x2AD7B1, 0x4489, 0x4461, 0x7BA9, 0x4D80, 0x5741], &[], 7, budget)?;
    f.strings(&[0x7BA9, 0x4D80, 0x5741])?;
    if f.get(0x73A4).is_some_and(|v| v.len() != 16 || v.iter().all(|&b| b == 0))
        || f.get(0x4461).is_some_and(|v| v.len() != 8) { return Err(BAD); }
    let scale = f.num(0x2AD7B1, 1_000_000)?;
    if scale == 0 || scale > u64::from(u32::MAX) { return Err(CLOCK); }
    let ticks = real(f.need(0x4489)?)?;
    let duration = ticks * scale as f64 / 1e9;
    if !duration.is_finite() || duration <= 0. || duration > 7200. { return Err(CLOCK); }
    Ok(Clock { tick: scale as f64 / 1e9, duration, ticks: ticks.ceil() as u64 })
}

#[derive(Clone, Copy)]
struct Track {
    number: u32,
    uid: u64,
    codec: &'static str,
    lace: bool,
    width: u32,
    height: u32,
    rate: u32,
    channels: u32,
    delay: usize,
    nal_width: usize,
}

fn dimensions(data: &[u8], budget: &mut usize) -> Checked<(u32, u32)> {
    let f = fields(data, &[0xB0, 0xBA, 0x9A, 0x9D, 0x53B8, 0x53C0, 0x54AA, 0x54BB,
        0x54CC, 0x54DD, 0x54B0, 0x54BA, 0x54B2, 0x54B3, 0x55B0], &[], 16, budget)?;
    let w = f.num(0xB0, 0)?;
    let h = f.num(0xBA, 0)?;
    if !(2..=8192).contains(&w) || !(2..=8192).contains(&h)
        || w * h > 16_777_216 || (w | h) & 1 != 0
        || !matches!(f.num(0x9A, 0)?, 0 | 2) || !matches!(f.num(0x9D, 0)?, 0 | 2)
        || f.num(0x54B3, 0)? > 2 {
        return Err(TRACK);
    }
    for id in [0x53B8, 0x53C0, 0x54AA, 0x54BB, 0x54CC, 0x54DD] {
        if f.num(id, 0)? != 0 { return Err(TRACK); }
    }
    let dw = f.num(0x54B0, w)?;
    let dh = f.num(0x54BA, h)?;
    match f.num(0x54B2, 0)? {
        0 if dw == w && dh == h => {}
        3 if dw > 0 && dh > 0 && dw <= 8192 && dh <= 8192 && dw * h == dh * w => {}
        _ => return Err(TRACK),
    }
    if let Some(colour) = f.get(0x55B0) {
        let c = fields(colour, &[0x55B1,0x55B2,0x55B3,0x55B4,0x55B5,0x55B6,0x55B7,
            0x55B8,0x55B9,0x55BA,0x55BB], &[], 11, budget)?;
        for e in c.0 {
            let n = uint(e.data)?;
            if n > 255 || e.id == 0x55B2 && !matches!(n, 0 | 8) { return Err(TRACK); }
        }
    }
    Ok((w as u32, h as u32))
}

fn avcc(mut data: &[u8]) -> Checked<usize> {
    let head = take(&mut data, 6)?;
    if head[0] != 1 || !matches!(head[1], 66 | 77 | 88 | 100)
        || head[4] & 0xfc != 0xfc || head[5] & 0xe0 != 0xe0 { return Err(TRACK); }
    let width = usize::from(head[4] & 3) + 1;
    if width == 3 { return Err(TRACK); }
    for kind in [7, 8] {
        let count = if kind == 7 { head[5] & 31 } else { byte(&mut data)? };
        if count == 0 || count > 32 { return Err(TRACK); }
        for _ in 0..count {
            let size = uint(take(&mut data, 2)?)? as usize;
            let unit = take(&mut data, size)?;
            if unit.len() < 2 || unit[0] & 0x9f != kind { return Err(TRACK); }
        }
    }
    if !data.is_empty() && !(head[1] == 100 && data == [0xfd, 0xf8, 0xf8, 0]) {
        return Err(TRACK);
    }
    Ok(width)
}

fn xiph(data: &mut &[u8]) -> Checked<usize> {
    let mut size = 0;
    loop {
        let b = byte(data)?;
        size += usize::from(b);
        if b < 255 { return Ok(size); }
    }
}

fn vorbis(mut data: &[u8], rate: u32, channels: u32) -> Checked<()> {
    if byte(&mut data)? != 2 || xiph(&mut data)? != 30 { return Err(TRACK); }
    let comment_len = xiph(&mut data)?;
    let ident = take(&mut data, 30)?;
    let mut comments = take(&mut data, comment_len)?;
    if &ident[..11] != b"\x01vorbis\x00\x00\x00\x00" || ident[11] as u32 != channels
        || ident[12..16] != rate.to_le_bytes() || ident[29] != 1
        || !(6..=13).contains(&(ident[28] & 15)) || !((ident[28] & 15)..=13).contains(&(ident[28] >> 4))
        || take(&mut comments, 7)? != b"\x03vorbis"
        || data.len() <= 7 || !data.starts_with(b"\x05vorbis") {
        return Err(TRACK);
    }
    let length = |s: &mut &[u8]| -> Checked<usize> {
        Ok(u32::from_le_bytes(take(s, 4)?.try_into().map_err(|_| BAD)?) as usize)
    };
    let vendor = length(&mut comments)?;
    text(take(&mut comments, vendor)?)?;
    let n = length(&mut comments)?;
    if n > 128 { return Err(LIMIT); }
    for _ in 0..n {
        let len = length(&mut comments)?;
        let tag = text(take(&mut comments, len)?)?.to_ascii_uppercase();
        if tag.starts_with("METADATA_BLOCK_PICTURE=") || tag.starts_with("COVERART=")
            || tag.starts_with("URL=") { return Err(TRACK); }
    }
    if comments != [1] { return Err(TRACK); }
    Ok(())
}

fn track(data: &[u8], webm: bool, budget: &mut usize) -> Checked<Track> {
    let f = fields(data, &[0xD7, 0x73C5, 0x83, 0xB9, 0x88, 0x55AA, 0x55AB, 0x55AC,
        0x55AD, 0x55AE, 0x55AF, 0x9C, 0x23E383, 0x536E, 0x22B59C, 0x22B59D, 0x86,
        0x63A2, 0x258688, 0x56AA, 0x56BB, 0xE0, 0xE1, 0x55EE], &[], 24, budget)?;
    // FFmpeg can write the default MaxBlockAdditionID explicitly. A
    // nonzero value still declares unsupported supplementary block data.
    if f.num(0x55EE, 0)? != 0 { return Err(TRACK); }
    let number = u32::try_from(f.num(0xD7, 0)?).map_err(|_| TRACK)?;
    let uid = f.num(0x73C5, 0)?;
    let private = f.get(0x63A2).unwrap_or_default();
    if number == 0 || uid == 0 || f.num(0xB9, 1)? != 1 || private.len() > MIB { return Err(TRACK); }
    f.strings(&[0x536E, 0x22B59C, 0x22B59D, 0x258688])?;
    for id in [0x88, 0x55AA, 0x55AB, 0x55AC, 0x55AD, 0x55AE, 0x55AF, 0x9C] {
        if f.num(id, 0)? > 1 { return Err(TRACK); }
    }
    if let Some(d) = f.get(0x23E383) {
        if !(1..=7_200_000_000_000).contains(&uint(d)?) { return Err(CLOCK); }
    }
    let codec = match (f.num(0x83, 0)?, f.need(0x86)?) {
        (1, b"V_VP8") if private.is_empty() => "VP8",
        (1, b"V_VP9") => "VP9",
        (1, b"V_MPEG4/ISO/AVC") if !webm => "H264",
        (2, b"A_VORBIS") => "Vorbis",
        (2, b"A_OPUS") => "Opus",
        _ => return Err(TRACK),
    };
    let delay = f.num(0x56AA, 0)?;
    let preroll = f.num(0x56BB, 0)?;
    if codec != "Opus" && (delay != 0 || preroll != 0) { return Err(CLOCK); }
    let mut t = Track { number, uid, codec, lace: f.num(0x9C, 1)? == 1, width: 0,
        height: 0, rate: 0, channels: 0, delay: 0, nal_width: 0 };
    if f.num(0x83, 0)? == 1 {
        if f.get(0xE1).is_some() { return Err(TRACK); }
        (t.width, t.height) = dimensions(f.need(0xE0)?, budget)?;
        if codec == "H264" { t.nal_width = avcc(private)?; }
        if codec == "VP9" {
            let mut seen = 0u8;
            let mut params = private;
            while !params.is_empty() {
                let p = take(&mut params, 3)?;
                if p[1] != 1 || !(1..=4).contains(&p[0]) || seen & (1 << p[0]) != 0
                    || p[0] == 1 && p[2] != 0 || p[0] == 3 && p[2] != 8
                    || p[0] == 4 && p[2] > 1 { return Err(TRACK); }
                seen |= 1 << p[0];
            }
        }
    } else {
        if f.get(0xE0).is_some() { return Err(TRACK); }
        let a = fields(f.need(0xE1)?, &[0xB5, 0x78B5, 0x9F, 0x6264], &[], 4, budget)?;
        let rate = a.get(0xB5).map_or(Ok(8000.), real)?;
        let channels = a.num(0x9F, 1)?;
        if !(8000.0..=192000.0).contains(&rate) || rate.fract() != 0.
            || !(1..=2).contains(&channels) || a.get(0x78B5).map_or(Ok(rate), real)? != rate
            || !matches!(a.num(0x6264, 16)?, 8 | 16 | 24 | 32) { return Err(TRACK); }
        t.rate = rate as u32;
        t.channels = channels as u32;
        if codec == "Vorbis" {
            vorbis(private, t.rate, t.channels)?;
        } else {
            if rate != 48000. || private.len() != 19 || !private.starts_with(b"OpusHead\x01")
                || private[9] as u32 != t.channels || private[16..] != [0, 0, 0]
                || !matches!(preroll, 0 | 80_000_000) { return Err(TRACK); }
            t.delay = u16::from_le_bytes([private[10], private[11]]) as usize;
            if delay.abs_diff((t.delay as u64 * 1_000_000_000 + 24_000) / 48_000) > 1 {
                return Err(CLOCK);
            }
        }
    }
    Ok(t)
}

fn opus_packet(mut packet: &[u8]) -> Checked<usize> {
    let toc = byte(&mut packet)?;
    let config = usize::from(toc >> 3);
    let samples = match config {
        0..=11 => [480, 960, 1920, 2880][config & 3],
        12..=15 => [480, 960][config & 1],
        _ => [120, 240, 480, 960][config & 3],
    };
    let (count, variable) = match toc & 3 {
        0 => (1, false),
        1 => (2, false),
        2 => (2, true),
        _ => {
            let flags = byte(&mut packet)?;
            if flags & 0x40 != 0 {
                let mut padding = 0;
                loop {
                    let next = byte(&mut packet)?;
                    padding += usize::from(next.min(254));
                    if next < 255 { break; }
                }
                packet = &packet[..packet.len().checked_sub(padding).ok_or(FRAME)?];
            }
            (usize::from(flags & 63), flags & 0x80 != 0)
        }
    };
    if count == 0 || count * samples > 5760 { return Err(FRAME); }
    if variable {
        let mut used = 0;
        for _ in 1..count {
            let len = usize::from(byte(&mut packet)?);
            used += if len < 252 { len } else { len + 4 * usize::from(byte(&mut packet)?) };
        }
        if packet.len().checked_sub(used).ok_or(FRAME)? > 1275 { return Err(FRAME); }
    } else if packet.len() % count != 0 || packet.len() / count > 1275 {
        return Err(FRAME);
    }
    Ok(count * samples)
}

fn video_packet(mut packet: &[u8], t: Track, key: bool) -> Checked<()> {
    match t.codec {
        "H264" => {
            let mut count = 0;
            let mut slice = false;
            let mut idr = false;
            while !packet.is_empty() {
                count += 1;
                let size = uint(take(&mut packet, t.nal_width)?)? as usize;
                let unit = take(&mut packet, size)?;
                if count > 4096 || size < 2 || unit[0] & 0x80 != 0 { return Err(FRAME); }
                match unit[0] & 31 {
                    1 => slice = true,
                    5 => { slice = true; idr = true; }
                    6..=12 => {}
                    _ => return Err(FRAME),
                }
            }
            if !slice || key && !idr { return Err(FRAME); }
        }
        "VP8" => {
            if packet.len() < 3 || key && packet[0] & 1 != 0 { return Err(FRAME); }
            if packet[0] & 1 == 0 {
                let p = take(&mut packet, 10)?;
                if p[3..6] != [0x9d, 1, 0x2a] || u16::from_le_bytes([p[6],p[7]]) as u32 != t.width
                    || u16::from_le_bytes([p[8],p[9]]) as u32 != t.height { return Err(FRAME); }
            }
        }
        "VP9" => {
            if packet.is_empty() || packet[0] & 0xf0 != 0x80 { return Err(FRAME); }
            if key {
                let p = take(&mut packet, 9)?;
                if p[0] & 12 != 0 || p[1..4] != [0x49,0x83,0x42] || p[4] >> 5 == 7 {
                    return Err(FRAME);
                }
                let bits = uint(&p[4..9])?;
                if ((bits >> 20) & 0xffff) + 1 != u64::from(t.width)
                    || ((bits >> 4) & 0xffff) + 1 != u64::from(t.height) { return Err(FRAME); }
            }
        }
        _ => return Err(TRACK),
    }
    Ok(())
}

#[derive(Default)]
struct Playback {
    video_start: Option<u64>,
    audio_start: Option<u64>,
    audio_last: Option<u64>,
    audio_packets: usize,
    opus_samples: usize,
    opus_transition: Option<(usize, f64)>,
    opus_end: Option<f64>,
    opus_padding: usize,
    padded: bool,
    blocks: usize,
}

fn audio_packets(
    mut data: &[u8], lace: u8, t: Track, state: &mut Playback,
) -> Checked<(usize, usize)> {
    if lace != 0 && !t.lace { return Err(FRAME); }
    let frames = if lace == 0 { 1 } else { usize::from(byte(&mut data)?) + 1 };
    if lace != 0 && frames < 2 || state.audio_packets + frames > 800_000 { return Err(LIMIT); }
    let mut sizes = [0usize; 256];
    let mut used = 0usize;
    for i in 0..frames - 1 {
        let size = match lace {
            1 => xiph(&mut data)?,
            2 if data.len() % frames == 0 => data.len() / frames,
            3 => {
                let (v, width) = vint(&mut data, false)?;
                let v = if i == 0 { v as i64 } else {
                    let bias = (1i64 << (7 * width - 1)) - 1;
                    sizes[i-1] as i64 + v as i64 - bias
                };
                usize::try_from(v).map_err(|_| FRAME)?
            }
            _ => return Err(FRAME),
        };
        used = used.checked_add(size).filter(|&n| n < data.len()).ok_or(FRAME)?;
        sizes[i] = size;
    }
    sizes[frames - 1] = data.len().checked_sub(used).ok_or(FRAME)?;
    let (mut total, mut last) = (0, 0);
    for &size in &sizes[..frames] {
        if size == 0 || size > MIB { return Err(FRAME); }
        let packet = take(&mut data, size)?;
        if t.codec == "Opus" {
            last = opus_packet(packet)?;
            total += last;
        } else if packet[0] & 1 != 0 {
            return Err(FRAME);
        }
    }
    state.audio_packets += frames;
    Ok((total, last))
}

#[derive(Clone, Copy)]
struct Tracks { video: Track, audio: Option<Track> }

struct Index {
    // Relative offsets are measured from the cluster payload. All positions
    // fit in u32 because the entire snapshot is bounded at 64 MiB.
    blocks: Vec<(u32, u32)>,
    has_video: bool,
    has_audio: bool,
}

fn cluster(
    data: &[u8], previous: Option<usize>, tracks: Tracks, clock: Clock,
    state: &mut Playback, budget: &mut usize,
) -> Checked<Index> {
    let fields_in_cluster = fields(data, &[0xE7, 0xAB], &[0xA3, 0xA0], 65_536, budget)?;
    if let Some(prev) = fields_in_cluster.get(0xAB) {
        if Some(uint(prev)?) != previous.map(|p| p as u64) { return Err(BAD); }
    }
    let mut index = Index { blocks: Vec::new(), has_video: false, has_audio: false };
    let mut base = None;
    for row in fields_in_cluster.0 {
        if row.id == 0xE7 {
            let tick = uint(row.data)?;
            if tick > clock.ticks { return Err(CLOCK); }
            base = Some(tick);
            continue;
        }
        if row.id == 0xAB { continue; }
        let (mut payload, padding, explicit) = if row.id == 0xA0 {
            let group = fields(row.data, &[0xA1,0x9B,0x75A2], &[], 3, budget)?;
            let padding = group.num(0x75A2, 0)?;
            if padding > 1_000_000_000 || group.get(0x75A2).is_some_and(|v| v.first().is_none_or(|b| b & 128 != 0)) {
                return Err(CLOCK);
            }
            (group.need(0xA1)?, padding, group.get(0x9B).map(uint).transpose()?)
        } else { (row.data, 0, None) };
        if payload.len() > 16 * MIB || state.blocks >= 800_000 { return Err(LIMIT); }
        state.blocks += 1;
        let number = u32::try_from(vint(&mut payload, false)?.0).map_err(|_| TRACK)?;
        let relative = i16::from_be_bytes(take(&mut payload, 2)?.try_into().map_err(|_| FRAME)?);
        let tick = base.ok_or(CLOCK)?.checked_add_signed(i64::from(relative)).ok_or(CLOCK)?;
        let flags = byte(&mut payload)?;
        let lace = (flags >> 1) & 3;
        if flags & 0x70 != 0 || row.id == 0xA0 && flags & 0x81 != 0 || payload.is_empty() {
            return Err(FRAME);
        }
        if tick >= clock.ticks || explicit.is_some_and(|n| n == 0 || n > clock.ticks - tick + 1) {
            return Err(CLOCK);
        }
        if number == tracks.video.number {
            let key = row.id == 0xA0 || flags & 0x80 != 0;
            if lace != 0 || padding != 0 || state.video_start.is_none() && !key { return Err(FRAME); }
            video_packet(payload, tracks.video, key)?;
            state.video_start.get_or_insert(tick);
            index.has_video = true;
        } else {
            let t = tracks.audio.filter(|a| a.number == number).ok_or(TRACK)?;
            if state.padded || state.audio_last.is_some_and(|last| tick <= last) { return Err(CLOCK); }
            state.audio_start.get_or_insert(tick);
            state.audio_last = Some(tick);
            let (samples, last) = audio_packets(payload, lace, t, state)?;
            let trim = ((padding * u64::from(t.rate) + 500_000_000) / 1_000_000_000) as usize;
            if t.codec == "Opus" {
                if trim >= last { return Err(CLOCK); }
                let start = tick as f64 * clock.tick - t.delay as f64 / 48_000.;
                // Gaps are part of the presentation. Reject overlaps beyond
                // quantization jitter. The decoder independently checks PCM
                // frame counts and timing before admitting a soundtrack.
                if state.opus_end.is_some_and(|end| end - start > 2. * clock.tick + 1. / 48_000.) {
                    return Err(CLOCK);
                }
                if state.opus_samples > 0 && state.opus_transition.is_none() {
                    state.opus_transition = state.opus_samples.checked_sub(t.delay)
                        .map(|frames| (frames, tick as f64 * clock.tick));
                }
                state.opus_samples = state.opus_samples.checked_add(samples - trim).ok_or(LIMIT)?;
                state.opus_padding = trim;
                let end = start + (samples - trim) as f64 / 48_000.;
                if end > clock.duration + 2. * clock.tick { return Err(CLOCK); }
                state.opus_end = Some(end);
            } else if trim > 4096 { return Err(CLOCK); }
            state.padded = padding > 0;
            index.has_audio = true;
        }
        index.blocks.push((row.at as u32, number));
    }
    if index.blocks.is_empty() { return Err(FRAME); }
    Ok(index)
}

fn seek_head(data: &[u8], segment: &Fields<'_>, budget: &mut usize) -> Checked<()> {
    let seeks = fields(data, &[], &[0x4DBB], 4096, budget)?;
    for entry in seeks.0 {
        let f = fields(entry.data, &[0x53AB, 0x53AC], &[], 2, budget)?;
        let id = u32::from_be_bytes(f.need(0x53AB)?.try_into().map_err(|_| BAD)?);
        let at = usize::try_from(uint(f.need(0x53AC)?)?).map_err(|_| BAD)?;
        let index = segment.0.binary_search_by_key(&at, |e| e.at).map_err(|_| BAD)?;
        if id == SEEK || segment.0[index].id != id { return Err(BAD); }
    }
    Ok(())
}

fn cues(
    data: &[u8], tracks: Tracks, clock: Clock, clusters: &[(usize, Index)], budget: &mut usize,
) -> Checked<()> {
    let points = fields(data, &[], &[0xBB], 65_536, budget)?;
    for point in points.0 {
        let p = fields(point.data, &[0xB3], &[0xB7], 3, budget)?;
        let tick = uint(p.need(0xB3)?)?;
        if tick >= clock.ticks || p.get(0xB7).is_none() { return Err(BAD); }
        for e in p.0.iter().filter(|e| e.id == 0xB7) {
            let f = fields(e.data, &[0xF7,0xF1,0xF0,0xB2,0x5378], &[], 5, budget)?;
            let track = u32::try_from(uint(f.need(0xF7)?)?).map_err(|_| BAD)?;
            let pos = usize::try_from(uint(f.need(0xF1)?)?).map_err(|_| BAD)?;
            let n = clusters.binary_search_by_key(&pos, |c| c.0).map_err(|_| BAD)?;
            let cluster = &clusters[n].1;
            if !(track == tracks.video.number && cluster.has_video
                || tracks.audio.is_some_and(|a| a.number == track) && cluster.has_audio)
                || f.num(0xB2, 0)? > clock.ticks - tick + 1 {
                return Err(BAD);
            }
            let mut target = None;
            if let Some(rel) = f.get(0xF0) {
                let rel = u32::try_from(uint(rel)?).map_err(|_| BAD)?;
                let i = cluster.blocks.binary_search_by_key(&rel, |b| b.0).map_err(|_| BAD)?;
                target = Some(i);
            }
            if let Some(block) = f.get(0x5378) {
                let i = usize::try_from(uint(block)?).map_err(|_| BAD)?.checked_sub(1).ok_or(BAD)?;
                if target.is_some_and(|found| i != found) { return Err(BAD); }
                target = Some(i);
            }
            if let Some(i) = target {
                if cluster.blocks.get(i).ok_or(BAD)?.1 != track { return Err(BAD); }
            }
        }
    }
    Ok(())
}

fn tags(data: &[u8], tracks: Tracks, budget: &mut usize) -> Checked<()> {
    if data.len() > MIB { return Err(LIMIT); }
    let entries = fields(data, &[], &[0x7373], 128, budget)?;
    for tag in entries.0 {
        let f = fields(tag.data, &[0x63C0], &[0x67C8], 128, budget)?;
        if let Some(target) = f.get(0x63C0) {
            let t = fields(target, &[0x68CA,0x63CA,0x63C5], &[], 3, budget)?;
            t.strings(&[0x63CA])?;
            t.num(0x68CA, 0)?;
            let uid = t.num(0x63C5, 0)?;
            if uid != 0 && uid != tracks.video.uid && !tracks.audio.is_some_and(|a| a.uid == uid) {
                return Err(BAD);
            }
        }
        for item in f.0.iter().filter(|e| e.id == 0x67C8) {
            let simple = fields(item.data, &[0x45A3, 0x447A, 0x4484, 0x4487], &[], 4, budget)?;
            let name = text(simple.need(0x45A3)?)?.to_ascii_uppercase();
            if name.is_empty() || name.contains("URL") || name.contains("LINK")
                || name.contains("ATTACH") || name.contains("FONT") || simple.num(0x4484, 1)? > 1 {
                return Err(BAD);
            }
            simple.strings(&[0x447A])?;
            text(simple.need(0x4487)?)?;
        }
    }
    Ok(())
}

fn parse(bytes: &[u8]) -> Checked<Movie> {
    if bytes.len() > 64 * MIB { return Err(LIMIT); }
    let mut budget = 1_200_000;
    let mut rest = bytes;
    let header = element(&mut rest, bytes.len())?;
    let root = element(&mut rest, bytes.len())?;
    if header.id != 0x1A45_DFA3 || root.id != 0x1853_8067 || !rest.is_empty() { return Err(BAD); }
    let webm = document(header.data, &mut budget)?;
    let segment = fields(root.data, &[INFO, TRACKS, SEEK, CUES, TAGS], &[CLUSTER], 32_768, &mut budget)?;
    let first = segment.0.iter().position(|e| e.id == CLUSTER).ok_or(FRAME)?;
    if segment.0[first..].iter().any(|e| matches!(e.id, INFO | TRACKS)) {
        return Err(BAD);
    }
    let clock = info(segment.need(INFO)?, &mut budget)?;
    let table = segment.need(TRACKS)?;
    if table.len() > 4 * MIB { return Err(LIMIT); }
    let entries = fields(table, &[], &[0xAE], 2, &mut budget)?;
    let (mut video, mut audio) = (None, None);
    for entry in entries.0 {
        let t = track(entry.data, webm, &mut budget)?;
        let slot = if t.rate == 0 { &mut video } else { &mut audio };
        if slot.replace(t).is_some() { return Err(TRACK); }
    }
    let video = video.ok_or(TRACK)?;
    if audio.is_some_and(|a| a.uid == video.uid || a.number == video.number) { return Err(TRACK); }
    if audio.is_some() && clock.tick > 0.05 { return Err(CLOCK); }
    let tracks = Tracks { video, audio };
    if let Some(seeks) = segment.get(SEEK) { seek_head(seeks, &segment, &mut budget)?; }
    if let Some(values) = segment.get(TAGS) { tags(values, tracks, &mut budget)?; }
    let mut clusters = Vec::new();
    let mut state = Playback::default();
    let mut previous = None;
    for e in segment.0.iter().filter(|e| e.id == CLUSTER) {
        let index = cluster(e.data, previous, tracks, clock, &mut state, &mut budget)?;
        clusters.push((e.at, index));
        previous = Some(e.end - e.at);
    }
    if let Some(points) = segment.get(CUES) { cues(points, tracks, clock, &clusters, &mut budget)?; }
    if audio.is_some() && state.audio_packets == 0 { return Err(FRAME); }
    let delay = audio.map_or(0, |a| a.delay);
    let opus_frames = state.opus_samples.checked_sub(delay).ok_or(CLOCK)?;
    if audio.is_some_and(|a| a.codec == "Opus") && opus_frames == 0 { return Err(CLOCK); }
    Ok(Movie {
        webm, video: video.codec, audio: audio.map(|a| a.codec), width: video.width,
        height: video.height, duration: clock.duration, tick_seconds: clock.tick,
        video_start: state.video_start.ok_or(FRAME)? as f64 * clock.tick,
        audio_start: state.audio_start.unwrap_or_default() as f64 * clock.tick,
        audio_rate: audio.map_or(0, |a| a.rate), audio_channels: audio.map_or(0, |a| a.channels),
        audio_delay: delay as f64 / 48_000., audio_packets: state.audio_packets,
        opus_transition: state.opus_transition,
        opus_end: state.opus_end, opus_frames, opus_padding: state.opus_padding,
    })
}

pub(super) fn movie(bytes: &[u8]) -> Result<Movie, String> {
    parse(bytes).map_err(str::to_owned)
}

#[cfg(test)]
#[test]
fn webm_accepts_only_default_block_addition_id() {
    let mut data = vec![
        0xd7, 0x81, 1, 0x73, 0xc5, 0x81, 2, 0x83, 0x81, 1,
        0x86, 0x85, b'V', b'_', b'V', b'P', b'9',
        0xe0, 0x86, 0xb0, 0x81, 64, 0xba, 0x81, 64,
    ];
    assert!(track(&data, true, &mut 100).is_ok());
    data.extend([0x55, 0xee, 0x81, 0]);
    assert!(track(&data, true, &mut 100).is_ok());
    *data.last_mut().unwrap() = 1;
    assert!(track(&data, true, &mut 100).is_err());
    *data.last_mut().unwrap() = 0;
    data.extend([0x55, 0xee, 0x81, 0]);
    assert!(track(&data, true, &mut 100).is_err());
}
