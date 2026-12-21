//! Probe the exact selected input through the same decoders used by native timeline playback.
use super::{aac, audio, container, footage, h264};
use image::{DynamicImage, ImageFormat};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};
pub(super) fn probe(
    bytes: &[u8],
    extension: &str,
    current: &impl Fn() -> bool,
) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>), String> {
    if !current() { return Err("Media inspection stopped".into()); }
    if extension == "wav" {
        let duration = audio::wave_duration(bytes)?;
        if !current() { return Err("Media inspection stopped".into()); }
        return Ok((None, duration, None));
    }
    if extension == "ogg" {
        let end = Instant::now() + Duration::from_secs(20);
        let duration = aac::vorbis::Audio::probe(bytes, &|| current() && Instant::now() < end)?;
        if !current() || Instant::now() >= end { return Err("Media inspection stopped".into()); }
        return Ok((None, duration, None));
    }
    if matches!(extension, "mp3" | "aac") {
        let end = Instant::now() + Duration::from_secs(20);
        let active = || current() && Instant::now() < end;
        let input = aac::Input::elementary(bytes, extension == "aac", &active)?;
        let _mta = h264::Mta::open()?;
        aac::probe(bytes, input, &active)?;
        let duration = input.timing().ok_or("Missing audio timing")?.duration();
        if !active() { return Err("Media inspection stopped".into()); }
        return Ok((None, duration, None));
    }
    if matches!(extension, "webm" | "mkv") {
        let end = Instant::now() + Duration::from_secs(20);
        let active = || current() && Instant::now() < end;
        let media = if extension == "webm" { "video/webm" } else { "video/x-matroska" };
        let _mta = h264::Mta::open()?;
        let mut decoder = footage::Footage::open_managed(bytes, media, &active)?;
        let movie = *decoder.movie().ok_or("Missing validated Matroska stream information")?;
        let result = thumbnail(&mut decoder, movie.duration, end, &active)?;
        let origin = decoder.origin_100ns().ok_or("Missing decoded video timestamp")?;
        // The soundtrack gets an independent cursor over the same original
        // bytes and the presentation timestamp of the first decoded picture.
        drop(decoder);
        aac::probe_matroska(bytes, &movie, origin, &active)?;
        if !active() { return Err("Movie inspection stopped".into()); }
        return Ok(result);
    }
    let (video, sound) = container::local_tracks(bytes)?;
    if !matches!(extension, "mp4" | "mov" | "m4a")
        || matches!(extension, "mp4" | "mov") != video
        || (extension == "m4a" && !sound)
    {
        return Err("The streams do not match the selected format.".into());
    }
    let duration = container::duration(bytes)?;
    if !(0.0..=7200.).contains(&duration) || duration == 0. {
        return Err("Choose media shorter than two hours.".into());
    }
    let _mta = h264::Mta::open()?;
    let end = Instant::now() + Duration::from_secs(20);
    let active = || current() && Instant::now() < end;
    if sound {
        aac::probe(bytes, aac::Input::Movie { video }, &active)?;
    }
    if !video {
        if !active() { return Err("Media inspection stopped".into()); }
        return Ok((None, duration, None));
    }
    let mut decoder = footage::Footage::open(bytes, &active)?;
    thumbnail(&mut decoder, duration, end, &active)
}

pub(super) fn probe_movie(
    file: &std::fs::File, media: &str, len: u64, current: &impl Fn() -> bool,
) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>), String> {
    let end = Instant::now() + Duration::from_secs(20);
    let active = || current() && Instant::now() < end;
    let held = file.try_clone().map_err(|_| "Original movie unavailable")?;
    let movie = footage::movies::Original::open(std::sync::Arc::new(held), media, len, &active)?;
    let _mta = h264::Mta::open()?;
    if movie.audio {
        let (mut requests, callback) = footage::asynchronous::Requests::new()?;
        let reader = movie.open_reader(&active, &callback)?;
        aac::probe_reader(reader, &mut requests, aac::Input::Movie { video: true }, &active)?;
    }
    let mut decoder = footage::Footage::open_file(&movie, &active)?;
    thumbnail(&mut decoder, movie.duration, end, &active)
}

fn thumbnail(
    decoder: &mut footage::Footage,
    duration: f64,
    end: Instant,
    current: &impl Fn() -> bool,
) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>), String> {
    let frame = decoder.at(0., end, current)?;
    let (w, h) = frame.dimensions();
    let (dw, dh) = thumbnail_dimensions(w, h)?;
    let thumb = image::imageops::resize(frame, dw, dh, image::imageops::FilterType::Lanczos3);
    let mut result = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(thumb)
        .write_to(&mut result, ImageFormat::Png)
        .map_err(|_| "Unable to encode the original movie thumbnail.")?;
    if !current() || Instant::now() >= end { return Err("Movie inspection stopped".into()); }
    Ok((Some((w, h)), duration, Some(result.into_inner())))
}

fn thumbnail_dimensions(w: u32, h: u32) -> Result<(u32, u32), String> {
    if w == 0 || h == 0 { return Err("Movie frame has invalid dimensions.".into()); }
    Ok(if w >= h {
        (
            256,
            ((u64::from(h) * 256 + u64::from(w) / 2) / u64::from(w)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(w) * 256 + u64::from(h) / 2) / u64::from(h)).max(1) as u32,
            256,
        )
    })
}

#[cfg(test)]
mod thumbnail_tests {
    use super::{probe, thumbnail_dimensions};

    #[::core::prelude::v1::test]
    fn cancelled_media_probe_stops_before_decoding() {
        for extension in ["wav", "ogg", "mp3", "mp4"] {
            assert_eq!(probe(&[], extension, &|| false).unwrap_err(), "Media inspection stopped");
        }
    }

    #[::core::prelude::v1::test]
    fn thumbnail_rejects_empty_dimensions_and_scales_extremes() {
        assert!(thumbnail_dimensions(0, 0).is_err());
        assert!(thumbnail_dimensions(0, 5).is_err());
        assert!(thumbnail_dimensions(5, 0).is_err());
        assert_eq!(thumbnail_dimensions(u32::MAX, 1).unwrap(), (256, 1));
        assert_eq!(thumbnail_dimensions(1, u32::MAX).unwrap(), (1, 256));
    }
}
