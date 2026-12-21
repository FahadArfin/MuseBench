use super::*;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::{LoopCount, Orientation},
};
use std::io::Cursor;

const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_ANIM_PIXELS: u64 = 32 * 1024 * 1024;
const INVALID: &str = "The image is damaged or has an unsupported encoding.";
const TOO_BIG: &str = "This image exceeds the preview size or animation limit.";

fn decode_error(error: image::ImageError) -> &'static str {
    match error {
        image::ImageError::Limits(limit) => match limit.kind() {
            image::error::LimitErrorKind::DimensionError
            | image::error::LimitErrorKind::InsufficientMemory => TOO_BIG,
            _ => INVALID,
        },
        _ => INVALID,
    }
}

pub(super) struct Picture {
    pub width: u32,
    pub height: u32,
    frames: Vec<Arc<RenderImage>>,
    ends_ms: Vec<u64>,
    loops: LoopCount,
    pixel_budget: u64,
}
impl Picture {
    fn check_size(w: u32, h: u32) -> Result<(), &'static str> {
        if w == 0 || h == 0 {
            Err(INVALID)
        } else if u64::from(w) * u64::from(h) > MAX_PIXELS {
            Err(TOO_BIG)
        } else {
            Ok(())
        }
    }
    fn limits() -> Limits {
        let mut limits = Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        limits
    }
    fn push(
        &mut self,
        mut pixels: image::RgbaImage,
        ms: u64,
        budget: &Deadline,
    ) -> Result<(), &'static str> {
        budget.check()?;
        Self::check_size(pixels.width(), pixels.height())?;
        if self.frames.is_empty() {
            (self.width, self.height) = pixels.dimensions();
        }
        if pixels.dimensions() != (self.width, self.height) {
            return Err(INVALID);
        }
        let count = self.frames.len() as u64 + 1;
        if count > 1000
            || count * u64::from(self.width) * u64::from(self.height) > self.pixel_budget
        {
            return Err(TOO_BIG);
        }
        for row in pixels.rows_mut() {
            budget.check()?;
            for pixel in row {
                pixel.0.swap(0, 2);
            }
        }
        self.frames
            .push(Arc::new(RenderImage::new(vec![Frame::new(pixels)])));
        self.ends_ms
            .push(self.ends_ms.last().copied().unwrap_or(0) + ms);
        Ok(())
    }
    fn animated<'a>(
        &mut self,
        decoder: impl AnimationDecoder<'a>,
        orientation: Orientation,
        budget: &Deadline,
    ) -> Result<(), &'static str> {
        self.loops = decoder.loop_count();
        for frame in decoder.into_frames() {
            budget.check()?;
            let frame = frame.map_err(decode_error)?;
            let (num, den) = frame.delay().numer_denom_ms();
            let ms = (u64::from(num) + u64::from(den) / 2) / u64::from(den.max(1));
            // Browsers play zero and one-centisecond GIF frames at a tenth of a second.
            let ms = if ms <= 10 { 100 } else { ms };
            let mut pixels = DynamicImage::ImageRgba8(frame.into_buffer());
            pixels.apply_orientation(orientation);
            self.push(pixels.into_rgba8(), ms, budget)?;
        }
        if self.frames.is_empty() {
            return Err(INVALID);
        }
        Ok(())
    }
    pub(super) fn open(bytes: &[u8], ext: &str, budget: &Deadline) -> Result<Self, &'static str> {
        Self::open_limited(bytes, ext, budget, MAX_ANIM_PIXELS)
    }
    pub(super) fn decoded_pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * self.frames.len() as u64
    }
    pub(super) fn open_limited(
        bytes: &[u8],
        ext: &str,
        budget: &Deadline,
        remaining: u64,
    ) -> Result<Self, &'static str> {
        let mut out = Self {
            width: 0,
            height: 0,
            frames: Vec::new(),
            ends_ms: Vec::new(),
            loops: LoopCount::Infinite,
            pixel_budget: remaining.min(MAX_ANIM_PIXELS),
        };
        if ext == "avif" {
            out.push(super::avif::decode(bytes, budget, remaining)?, 0, budget)?;
            return Ok(out);
        }
        if ext == "svg" {
            out.push(super::vector::decode(bytes, budget)?, 0, budget)?;
            return Ok(out);
        }
        let fmt = ImageFormat::from_extension(ext).ok_or(INVALID)?;
        if image::guess_format(bytes).ok() != Some(fmt) {
            return Err(INVALID);
        }
        let reader = || ImageReader::with_format(Cursor::new(bytes), fmt);
        let (w, h) = reader().into_dimensions().map_err(decode_error)?;
        Self::check_size(w, h)?;
        if u64::from(w) * u64::from(h) > remaining {
            return Err(TOO_BIG);
        }
        budget.check()?;
        match fmt {
            ImageFormat::Gif => {
                let mut gif = GifDecoder::new(Cursor::new(bytes)).map_err(decode_error)?;
                gif.set_limits(Self::limits()).map_err(decode_error)?;
                out.animated(gif, Orientation::NoTransforms, budget)?;
                if out.frames.len() > 1 {
                    // The image facade merges an absent GIF application extension with
                    // explicit infinite repetition. Preserve the decoded container distinction.
                    let metadata = gif::DecodeOptions::new()
                        .read_info(Cursor::new(bytes))
                        .map_err(|_| INVALID)?;
                    out.loops = match metadata.repeat() {
                        gif::Repeat::Infinite => LoopCount::Infinite,
                        gif::Repeat::Finite(repeats) => LoopCount::Finite(
                            std::num::NonZeroU32::new(u32::from(repeats) + 1).unwrap(),
                        ),
                    };
                }
                return Ok(out);
            }
            ImageFormat::Png => {
                let mut png = PngDecoder::with_limits(Cursor::new(bytes), Self::limits())
                    .map_err(decode_error)?;
                let orientation = png.orientation().map_err(decode_error)?;
                if png.is_apng().map_err(decode_error)? {
                    out.animated(png.apng().map_err(decode_error)?, orientation, budget)?;
                    return Ok(out);
                }
            }
            ImageFormat::WebP => {
                let mut webp = WebPDecoder::new(Cursor::new(bytes)).map_err(decode_error)?;
                if webp.has_animation() {
                    webp.set_limits(Self::limits()).map_err(decode_error)?;
                    let orientation = webp.orientation().map_err(decode_error)?;
                    out.animated(webp, orientation, budget)?;
                    return Ok(out);
                }
            }
            _ => {}
        }
        let mut reader = reader();
        reader.limits(Self::limits());
        let mut decoder = reader.into_decoder().map_err(decode_error)?;
        let orientation = decoder.orientation().map_err(decode_error)?;
        let mut pixels = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
        budget.check()?;
        pixels.apply_orientation(orientation);
        out.push(pixels.into_rgba8(), 0, budget)?;
        Ok(out)
    }
    fn frame_at(&self, time: u64) -> (usize, Option<u64>) {
        if self.frames.len() == 1 {
            return (0, None);
        }
        let total = *self.ends_ms.last().expect("nonempty decoded image");
        if let LoopCount::Finite(n) = self.loops {
            if time >= total.saturating_mul(u64::from(n.get())) {
                return (self.frames.len() - 1, None);
            }
        }
        let cycle = time % total;
        let i = self.ends_ms.partition_point(|t| *t <= cycle);
        (i, Some(self.ends_ms[i] - cycle))
    }
    pub(super) fn first_frame(&self) -> Arc<RenderImage> {
        self.frames[0].clone()
    }
    pub(super) fn frame_count(&self) -> usize {
        self.frames.len()
    }
}

pub(super) struct Player {
    pub picture: Arc<Picture>,
    start: Option<Instant>,
    elapsed: Duration,
    timer: Option<Task<()>>,
    activation: Option<Subscription>,
}
impl Player {
    pub(super) fn new(picture: Arc<Picture>) -> Self {
        Self {
            picture,
            start: None,
            elapsed: Duration::ZERO,
            timer: None,
            activation: None,
        }
    }
}
impl Render for Player {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.activation.is_none() && self.picture.frames.len() > 1 {
            self.activation = Some(cx.observe_window_activation(w, |_, _, cx| cx.notify()));
        }
        let now = Instant::now();
        let playing = self.picture.frames.len() > 1 && w.is_window_active() && !cx.reduce_motion();
        let elapsed = if playing {
            self.elapsed + now.duration_since(*self.start.get_or_insert(now))
        } else {
            if let Some(start) = self.start.take() {
                self.elapsed += now.duration_since(start);
            }
            self.timer.take();
            if cx.reduce_motion() {
                Duration::ZERO
            } else {
                self.elapsed
            }
        };
        let (idx, next) = self.picture.frame_at(elapsed.as_millis() as u64);
        if let Some(ms) = next.filter(|_| playing && self.timer.is_none()) {
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.timer = None;
                    cx.notify();
                });
            }));
        }
        img(self.picture.frames[idx].clone()).size_full()
    }
}

#[cfg(test)]
pub(super) fn assert_chart(picture: &Picture) {
    assert_eq!(
        (picture.width, picture.height, picture.frame_count()),
        (64, 48, 1)
    );
    let bgra = picture.frames[0].as_bytes(0).unwrap();
    for (x, expected) in [(10usize, [173u8, 100, 18, 255]), (52, [39, 85, 221, 255])] {
        let start = (20 * 64 + x) * 4;
        for (&seen, want) in bgra[start..start + 4].iter().zip(expected) {
            assert!(seen.abs_diff(want) <= 5, "pixel {x}: {seen} != {want}");
        }
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn image_limits_distinguish_invalid_data_from_pixel_and_animation_budgets() {
        assert_eq!(Picture::check_size(0, 1), Err(INVALID));
        assert_eq!(Picture::check_size(4096, 4096), Ok(()));
        assert_eq!(Picture::check_size(4097, 4096), Err(TOO_BIG));
        let budget = Deadline::new(Arc::new(AtomicBool::new(true)));
        assert!(matches!(Picture::open(b"not an image", "gif", &budget), Err(INVALID)));
        let mut picture = Picture {
            width: 0, height: 0, frames: Vec::new(), ends_ms: Vec::new(),
            loops: LoopCount::Infinite, pixel_budget: 8,
        };
        let pixels = image::RgbaImage::new(2, 2);
        assert_eq!(picture.push(pixels.clone(), 20, &budget), Ok(()));
        assert_eq!(picture.push(pixels.clone(), 20, &budget), Ok(()));
        assert_eq!(picture.push(pixels, 20, &budget), Err(TOO_BIG));
        assert_eq!(picture.frame_count(), 2);
    }

    #[::core::prelude::v1::test]
    fn animation_frame_count_limit_is_enforced_at_boundary() {
        let budget = Deadline::new(Arc::new(AtomicBool::new(true)));
        let mut picture = Picture {
            width: 0, height: 0, frames: Vec::new(), ends_ms: Vec::new(),
            loops: LoopCount::Infinite, pixel_budget: 1001,
        };
        for _ in 0..1000 {
            assert_eq!(picture.push(image::RgbaImage::new(1, 1), 20, &budget), Ok(()));
        }
        assert_eq!(picture.push(image::RgbaImage::new(1, 1), 20, &budget), Err(TOO_BIG));
        assert_eq!(picture.frame_count(), 1000);
    }

    #[::core::prelude::v1::test]
    fn image_preview_rejects_mismatched_format_and_cancelled_decode() {
        use image::codecs::png::PngEncoder;
        use image::ImageEncoder;
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let budget = Deadline::new(live.clone());
        assert!(matches!(Picture::open(&png, "gif", &budget), Err(INVALID)));
        assert!(Picture::open(&png, "png", &budget).is_ok());
        live.store(false, Ordering::Release);
        assert!(matches!(Picture::open(&png, "png", &budget), Err("Preview closed.")));
    }

    #[::core::prelude::v1::test]
    fn decoder_resource_limits_report_size_guidance() {
        use image::error::{LimitError, LimitErrorKind};
        for kind in [LimitErrorKind::DimensionError, LimitErrorKind::InsufficientMemory] {
            assert_eq!(decode_error(image::ImageError::Limits(LimitError::from_kind(kind))), TOO_BIG);
        }
        assert_eq!(decode_error(image::ImageError::IoError(std::io::ErrorKind::InvalidData.into())), INVALID);
    }

    #[::core::prelude::v1::test]
    fn animated_image_respects_remaining_aggregate_budget() {
        use image::{Delay, RgbaImage, codecs::gif::GifEncoder};
        let mut encoded = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut encoded);
            for _ in 0..2 {
                encoder.encode_frame(Frame::from_parts(
                    RgbaImage::new(2, 2), 0, 0, Delay::from_numer_denom_ms(20, 1),
                )).unwrap();
            }
        }
        let budget = Deadline::new(Arc::new(AtomicBool::new(true)));
        assert!(matches!(Picture::open_limited(&encoded, "gif", &budget, 7), Err(TOO_BIG)));
        let image = Picture::open_limited(&encoded, "gif", &budget, 8).unwrap();
        assert_eq!(image.decoded_pixels(), 8);
    }

    #[::core::prelude::v1::test]
    fn finite_animated_image_keeps_distinct_frames_and_ends_on_its_final_frame() {
        use image::{
            Delay, RgbaImage,
            codecs::gif::{GifEncoder, Repeat},
        };
        let mut encoded = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut encoded);
            encoder.set_repeat(Repeat::Finite(2)).unwrap();
            for (color, delay) in [([255u8, 0, 0, 255], 40), ([0, 0, 255, 255], 70)] {
                let pixels = RgbaImage::from_pixel(2, 3, image::Rgba(color));
                encoder
                    .encode_frame(Frame::from_parts(
                        pixels,
                        0,
                        0,
                        Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        let budget = Deadline::new(Arc::new(AtomicBool::new(true)));
        let image = Picture::open(&encoded, "gif", &budget).unwrap();
        assert_eq!(image.ends_ms, [40, 110]);
        assert_eq!(image.frame_at(40), (1, Some(70)));
        assert_eq!(image.frame_at(110), (0, Some(40)));
        assert_eq!(image.frame_at(219), (1, Some(1)));
        assert_eq!(image.frame_at(220), (0, Some(40)));
        assert_eq!(image.frame_at(330), (1, None));
        let ext = encoded
            .windows(11)
            .position(|b| b == b"NETSCAPE2.0")
            .unwrap()
            - 3;
        let mut once = encoded.clone();
        once.drain(ext..ext + 19);
        let once = Picture::open(&once, "gif", &budget).unwrap();
        assert_eq!(once.frame_at(110), (1, None));
        assert_eq!(image.frames[0].as_bytes(0).unwrap()[..4], [0, 0, 255, 255]);
        assert_eq!(image.frames[1].as_bytes(0).unwrap()[..4], [255, 0, 0, 255]);
    }
}
