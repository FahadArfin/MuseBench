use super::*;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader};
use std::io::{Cursor, Read, Seek};

// Keep the extension when shortening a display name, without splitting a UTF-16 surrogate pair.
fn bounded_media_name(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    let suffix = format!(".{ext}");
    let suffix_units = suffix.encode_utf16().count();
    if stem.is_empty() || suffix_units >= 200 { return None; }
    let mut result = String::new();
    let mut units = 0;
    for ch in stem.chars() {
        if units + ch.len_utf16() + suffix_units > 200 { break; }
        units += ch.len_utf16();
        result.push(ch);
    }
    if result.is_empty() { return None; }
    result.push_str(&suffix);
    Some(result)
}

// Check revocation between bounded reads so a cancelled import does not keep
// consuming a large file after its owner has gone away.
fn read_current(reader: &mut impl Read, bytes: &mut [u8], current: &impl Fn() -> bool) -> Result<()> {
    for chunk in bytes.chunks_mut(256 * 1024) {
        if !current() { return Err(WorkSaveError::Rejected); }
        reader.read_exact(chunk).map_err(|_| WorkSaveError::Rejected)?;
    }
    if !current() { return Err(WorkSaveError::Rejected); }
    Ok(())
}

pub(super) type Probe = (Option<(u32, u32)>, f64, Option<Vec<u8>>);
pub(in super::super) struct Source {
    pub(in super::super) name: String,
    pub(in super::super) extension: &'static str,
    pub(in super::super) media: &'static str,
    pub(in super::super) bytes: Vec<u8>,
    pub(super) movie: Option<(File, u64)>,
    pub(in super::super) digest: String,
    pub(in super::super) size: Option<(u32, u32)>,
    pub(in super::super) duration: Option<f64>,
    pub(in super::super) thumbnail: Option<Vec<u8>>,
}

fn raster(data: &[u8], format: ImageFormat) -> Result<((u32, u32), Vec<u8>)> {
    use WorkSaveError::Rejected;
    if data.len() > 25 * 1024 * 1024 || image::guess_format(data).ok() != Some(format) {
        return Err(Rejected);
    }
    if format == ImageFormat::WebP
        && (data.len() < 30
            || data
                .get(4..8)
                .and_then(|x| x.try_into().ok())
                .map(u32::from_le_bytes)
                .map(u64::from)
                != Some(data.len() as u64 - 8)
            || !matches!(data.get(12..16), Some(b"VP8X" | b"VP8 " | b"VP8L")))
    {
        return Err(Rejected);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(192 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Rejected)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 24_000_000 {
        return Err(Rejected);
    }
    let orientation = decoder.orientation().map_err(|_| Rejected)?;
    if format != ImageFormat::Jpeg && orientation != image::metadata::Orientation::NoTransforms {
        return Err(WorkSaveError::Compatibility);
    }
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(|_| Rejected)?;
    decoded.apply_orientation(orientation);
    let size = decoded.dimensions();
    let thumb = if size.0 <= 256 && size.1 <= 256 {
        decoded
    } else {
        decoded.resize(256, 256, image::imageops::FilterType::Lanczos3)
    };
    let mut out = Cursor::new(Vec::new());
    thumb
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|_| Rejected)?;
    if out.get_ref().len() > 2 * 1024 * 1024 {
        return Err(Rejected);
    }
    Ok((size, out.into_inner()))
}

impl Source {
    /// Canonical little-endian PCM16 WAVE only; no metadata or trailing chunks.
    /// The exact validated bytes are retained and later content-addressed.
    pub(in super::super) fn narration_duration(wav: &[u8]) -> Result<f64> {
        const MAX_BYTES: usize = 16 * 1024 * 1024;
        if !(45..=MAX_BYTES).contains(&wav.len())
            || wav.get(0..4) != Some(b"RIFF") || wav.get(8..16) != Some(b"WAVEfmt ")
            || wav.get(36..40) != Some(b"data") { return Err(Compatibility); }
        let word = |at: usize| -> Result<u16> {
            Ok(u16::from_le_bytes(wav.get(at..at+2).ok_or(Compatibility)?.try_into().map_err(|_| Compatibility)?))
        };
        let dword = |at: usize| -> Result<u32> {
            Ok(u32::from_le_bytes(wav.get(at..at+4).ok_or(Compatibility)?.try_into().map_err(|_| Compatibility)?))
        };
        let channels = word(22)?;
        let rate = dword(24)?;
        let data = dword(40)? as usize;
        if dword(4)? as usize != wav.len() - 8 || dword(16)? != 16
            || word(20)? != 1 || !(1..=2).contains(&channels)
            || !(8_000..=48_000).contains(&rate) || word(34)? != 16
            || data != wav.len() - 44 { return Err(Compatibility); }
        let stride = channels * 2;
        let bytes_per_second = rate.checked_mul(u32::from(stride)).ok_or(Compatibility)?;
        if word(32)? != stride || dword(28)? != bytes_per_second
            || data == 0 || data % usize::from(stride) != 0 { return Err(Compatibility); }
        let duration = data as f64 / f64::from(bytes_per_second);
        if !(0.0..=180.0).contains(&duration) || duration == 0.0 { return Err(Compatibility); }
        Ok(duration)
    }

    pub(in super::super) fn narration(wav: Vec<u8>) -> Result<Self> {
        let duration = Self::narration_duration(&wav)?;
        Self::from_package("Windows narration.wav".into(), "audio/wav", wav,
            |_, _| Ok((None, duration, None)))
    }

    /// Import an audio derivative without registering the movie as playable footage.
    /// Only the selected handle crosses the decoder boundary.
    pub(in super::super) fn soundtrack(
        mut selected: File,
        current: &impl Fn() -> bool,
        decode: impl FnOnce(File, &str) -> Result<(Vec<u8>, u32, u16)>,
    ) -> Result<Self> {
        let identity = file_identity(&selected)?;
        check_regular(&selected, identity)?;
        let path = normalized_path(&selected, 0)?;
        let path = Path::new(&path);
        let media = match path.extension().and_then(|v| v.to_str())
            .map(str::to_ascii_lowercase).as_deref() {
            Some("mkv") => "video/x-matroska",
            Some("webm") => "video/webm",
            _ => return Err(Compatibility),
        };
        let stem = path.file_stem().and_then(|v| v.to_str())
            .filter(|v| !v.trim().is_empty() && !v.chars().any(char::is_control))
            .ok_or(Rejected)?;
        let mut name = String::new();
        let mut units = 0;
        for c in stem.chars() {
            units += c.len_utf16();
            if units > 180 { break; }
            name.push(c);
        }
        name.push_str(" - soundtrack.wav");
        let before = selected.metadata().map_err(|_| Rejected)?;
        if !(1..=256 * 1024 * 1024).contains(&before.len()) || !current() {
            return Err(Compatibility);
        }
        selected.rewind().map_err(|_| Rejected)?;
        let (pcm, rate, channels) = decode(selected.try_clone().map_err(|_| Rejected)?, media)?;
        let after = selected.metadata().map_err(|_| Rejected)?;
        if file_identity(&selected)? != identity || before.len() != after.len()
            || before.modified().map_err(|_| Rejected)? != after.modified().map_err(|_| Rejected)?
            || !current() {
            return Err(Rejected);
        }
        if !(8000..=192000).contains(&rate) || !(1..=2).contains(&channels)
            || pcm.is_empty() || pcm.len() > 64 * 1024 * 1024 - 44
            || pcm.len() % (usize::from(channels) * 2) != 0 {
            return Err(Compatibility);
        }
        let size = pcm.len() as u32;
        let stride = channels * 2;
        let bytes_per_second = rate * u32::from(stride);
        let duration = f64::from(size) / f64::from(bytes_per_second);
        let mut wav = Vec::with_capacity(pcm.len() + 44);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(size + 36).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&bytes_per_second.to_le_bytes());
        wav.extend_from_slice(&stride.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&size.to_le_bytes());
        wav.extend_from_slice(&pcm);
        drop(pcm);
        Self::from_verified_bytes(name, "wav", "audio/wav", None, wav, |_, _| Ok((None, duration, None)))
    }
    pub(in super::super) fn read(
        selected: File,
        probe: impl FnOnce(&[u8], &str) -> Result<Probe>,
    ) -> Result<Self> {
        if selected.metadata().map_err(|_| Rejected)?.len() > 64 * 1024 * 1024 {
            return Err(Compatibility);
        }
        Self::read_streaming(selected, &|| true, probe, |_, _, _| Err(Compatibility))
    }
    pub(in super::super) fn read_streaming(
        mut selected: File,
        current: &impl Fn() -> bool,
        probe: impl FnOnce(&[u8], &str) -> Result<Probe>,
        probe_movie: impl FnOnce(&File, &str, u64) -> Result<Probe>,
    ) -> Result<Self> {
        use WorkSaveError::{Compatibility, Rejected};
        let identity = file_identity(&selected)?;
        check_regular(&selected, identity)?;
        let path = normalized_path(&selected, 0)?;
        let name = Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
            .ok_or(Rejected)?;
        let name = bounded_media_name(name).ok_or(Compatibility)?;
        let ext = Path::new(&name)
            .extension()
            .and_then(|s| s.to_str())
            .ok_or(Rejected)?
            .to_ascii_lowercase();
        let (extension, media, format) = match ext.as_str() {
            "png" => ("png", "image/png", Some(ImageFormat::Png)),
            "jpeg" | "jpg" => ("jpg", "image/jpeg", Some(ImageFormat::Jpeg)),
            "webp" => ("webp", "image/webp", Some(ImageFormat::WebP)),
            "mp4" => ("mp4", "video/mp4", None),
            "mov" => ("mov", "video/quicktime", None),
            "webm" => ("webm", "video/webm", None),
            "mkv" => ("mkv", "video/x-matroska", None),
            "mp3" => ("mp3", "audio/mpeg", None),
            "aac" => ("aac", "audio/aac", None),
            "ogg" => ("ogg", "audio/ogg", None),
            "m4a" => ("m4a", "audio/mp4", None),
            "wav" => ("wav", "audio/wav", None),
            _ => return Err(Compatibility),
        };
        let len = selected.metadata().map_err(|_| Rejected)?.len();
        if matches!(extension, "mp4" | "mov") && len > 64 * 1024 * 1024 {
            if len > MOVIE_LIMIT {
                return Err(Compatibility);
            }
            if !current() {
                return Err(Rejected);
            }
            let before = selected.metadata().and_then(|m| m.modified()).map_err(|_| Rejected)?;
            let digest = hex(&walk_movie(&selected, len, current, |_| Ok(()))?);
            let info = probe_movie(&selected, media, len)?;
            if !current() || file_identity(&selected)? != identity
                || selected.metadata().and_then(|m| m.modified()).map_err(|_| Rejected)? != before
                || selected.metadata().map_err(|_| Rejected)?.len() != len {
                return Err(Rejected);
            }
            let (size, duration, thumbnail) = Self::checked_probe(extension, info)?;
            return Ok(Self {
                name, extension, media, bytes: Vec::new(), movie: Some((selected, len)),
                digest, size, duration: Some(duration), thumbnail,
            });
        }
        if !(1..=64 * 1024 * 1024).contains(&len) || format.is_some() && len > 25 * 1024 * 1024 {
            return Err(Compatibility);
        }
        if !current() { return Err(Rejected); }
        let modified = selected.metadata().and_then(|m| m.modified()).map_err(|_| Rejected)?;
        selected.rewind().map_err(|_|Rejected)?;
        let mut bytes = vec![0; len as usize];
        read_current(&mut selected, &mut bytes, current)?;
        if selected.metadata().map_err(|_| Rejected)?.len() != len
            || selected.metadata().and_then(|m| m.modified()).map_err(|_| Rejected)? != modified
            || file_identity(&selected)? != identity
        {
            return Err(Rejected);
        }
        Self::from_verified_bytes(name,extension,media,format,bytes,probe)
    }
    pub(in super::super) fn from_package(name:String,media:&str,bytes:Vec<u8>,probe:impl FnOnce(&[u8],&str)->Result<Probe>)->Result<Self>{
        let (ext,media,format)=match media{
            "image/png"=>("png","image/png",Some(ImageFormat::Png)),
            "image/jpeg"=>("jpg","image/jpeg",Some(ImageFormat::Jpeg)),
            "image/webp"=>("webp","image/webp",Some(ImageFormat::WebP)),
            "video/mp4"=>("mp4","video/mp4",None),
            "video/quicktime"=>("mov","video/quicktime",None),
            "video/webm"=>("webm","video/webm",None),
            "video/x-matroska"=>("mkv","video/x-matroska",None),
            "audio/mpeg"=>("mp3","audio/mpeg",None),
            "audio/aac"=>("aac","audio/aac",None),
            "audio/ogg"=>("ogg","audio/ogg",None),
            "audio/mp4"=>("m4a","audio/mp4",None),
            "audio/wav"=>("wav","audio/wav",None),
            _=>return Err(Compatibility),
        };
        Self::from_verified_bytes(name,ext,media,format,bytes,probe)
    }
    fn from_verified_bytes(name:String,extension:&'static str,media:&'static str,format:Option<ImageFormat>,bytes:Vec<u8>,probe:impl FnOnce(&[u8],&str)->Result<Probe>)->Result<Self>{
        if bytes.is_empty()||bytes.len()>64*1024*1024{return Err(Compatibility);}
        let digest = hex(&Sha256::digest(&bytes));
        let (size, duration, thumbnail) = if let Some(format) = format {
            let (size, thumb) = raster(&bytes, format)?;
            (Some(size), None, Some(thumb))
        } else {
            let (size, duration, thumbnail) = Self::checked_probe(extension, probe(&bytes, extension)?)?;
            (size, Some(duration), thumbnail)
        };
        Ok(Self {
            name, extension, media, bytes, movie: None, digest, size, duration, thumbnail,
        })
    }
    fn checked_probe(extension: &str, info: Probe) -> Result<Probe> {
            let (size, duration, thumbnail) = info;
            if !duration.is_finite()
                || !(0.0..=7200.0).contains(&duration)
                || duration == 0.0
                || size.is_some() != matches!(extension, "mp4" | "mov" | "webm" | "mkv")
                || size.is_some_and(|(w, h)| w == 0 || w > 8192 || h == 0 || h > 8192)
                || size.is_some() != thumbnail.is_some()
            {
                return Err(Rejected);
            }
            if let Some(t) = &thumbnail {
                if t.len() > 2 * 1024 * 1024
                    || ImageReader::with_format(Cursor::new(t), ImageFormat::Png)
                        .into_dimensions()
                        .ok()
                        .is_none_or(|(w, h)| w == 0 || w > 256 || h == 0 || h > 256)
                {
                    return Err(Rejected);
                }
            }
            Ok((size, duration, thumbnail))
    }
}

#[cfg(test)]
mod narration_tests {
    use super::*;

    fn pcm16(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
        let data = frames * usize::from(channels) * 2;
        let stride = channels * 2;
        let mut wav = Vec::with_capacity(data + 44);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((data + 36) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * u32::from(stride)).to_le_bytes());
        wav.extend_from_slice(&stride.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data as u32).to_le_bytes());
        wav.resize(44 + data, 0);
        wav
    }

    #[test]
    fn narration_requires_complete_bounded_canonical_pcm16() {
        let wav = pcm16(8_000, 1, 8_000);
        assert_eq!(Source::narration_duration(&wav), Ok(1.0));
        let source = Source::narration(wav.clone()).unwrap();
        assert_eq!(source.name, "Windows narration.wav");
        assert_eq!(source.media, "audio/wav");
        assert_eq!(source.duration, Some(1.0));
        assert_eq!(source.bytes, wav);
        assert_eq!(Source::narration_duration(&pcm16(8_000, 1, 8_000 * 180)), Ok(180.0));
        assert!(Source::narration_duration(&pcm16(8_000, 1, 8_000 * 180 + 1)).is_err());
        assert!(Source::narration_duration(&pcm16(48_001, 1, 8_000)).is_err());
        assert!(Source::narration_duration(&pcm16(8_000, 3, 8_000)).is_err());
        for (offset, value) in [(4, 0), (16, 17), (20, 3), (28, 0), (32, 4), (34, 8), (40, 0)] {
            let mut malformed = wav.clone();
            malformed[offset] = value;
            assert!(Source::narration_duration(&malformed).is_err(), "offset {offset}");
        }
        let mut truncated = wav.clone(); truncated.pop();
        assert!(Source::narration_duration(&truncated).is_err());
        let mut trailing = wav.clone(); trailing.extend_from_slice(b"JUNK");
        assert!(Source::narration_duration(&trailing).is_err());
        assert!(Source::narration_duration(&vec![0; 16 * 1024 * 1024 + 1]).is_err());
        assert!(Source::narration_duration(&pcm16(8_000, 1, 0)).is_err());
    }
}

#[cfg(test)]
mod bounded_media_name_tests {
    use super::bounded_media_name;
    #[test]
    fn long_unicode_name_keeps_extension_and_scalar_boundaries() {
        let name = format!("{}😀.png", "a".repeat(195));
        let bounded = bounded_media_name(&name).unwrap();
        assert_eq!(bounded, format!("{}.png", "a".repeat(195)));
        assert!(bounded.encode_utf16().count() <= 200);
        assert_eq!(bounded_media_name("photo😀.png").as_deref(), Some("photo😀.png"));
    }
}

#[cfg(test)]
mod read_current_tests {
    use super::read_current;
    use std::{cell::Cell, io::Cursor};

    #[test]
    fn cancelled_import_stops_between_chunks() {
        let mut reader = Cursor::new(vec![7; 512 * 1024]);
        let mut bytes = vec![0; 512 * 1024];
        let checks = Cell::new(0);
        let current = || { checks.set(checks.get() + 1); checks.get() == 1 };
        assert!(read_current(&mut reader, &mut bytes, &current).is_err());
        assert_eq!(reader.position(), 256 * 1024);
    }

    #[test]
    fn completed_import_checks_for_late_revocation() {
        let mut reader = Cursor::new(vec![7; 3]);
        let mut bytes = vec![0; 3];
        let checks = Cell::new(0);
        let current = || { checks.set(checks.get() + 1); checks.get() == 1 };
        assert!(read_current(&mut reader, &mut bytes, &current).is_err());
    }
}
