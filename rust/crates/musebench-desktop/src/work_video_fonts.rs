//! Shape saved video text against original Windows font candidates with explicit glyph coverage.
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap, fontdb,
};
use image::{Pixel, Rgba, RgbaImage};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::Arc,
};
use windows::Win32::{
    Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_Fonts, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};
// Validate before the float-to-integer cast, whose saturating behavior can
// otherwise turn NaN, negative padding or oversized geometry into valid sizes.
fn logical_dimension(value: f32) -> Result<u32, String> {
    if !value.is_finite() || value < 0. || value.ceil().max(1.) > 8192. {
        return Err("Video text exceeds its safe pixel limit".into());
    }
    Ok(value.ceil().max(1.) as u32)
}

fn visible(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(c as u32,0xad|0x34f|0x61c|0x115f..=0x1160|0x17b4..=0x17b5|0x180b..=0x180f|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0x3164|0xfe00..=0xfe0f|0xfeff|0xffa0|0xfff0..=0xfff8|0x1bca0..=0x1bca3|0x1d173..=0x1d17a|0xe0000..=0xe0fff)
}
fn directory() -> Result<PathBuf, String> {
    unsafe {
        let folder = SHGetKnownFolderPath(&FOLDERID_Fonts, KF_FLAG_DONT_VERIFY, None)
            .map_err(|_| "Windows font directory is unavailable")?;
        let value = folder.to_string();
        CoTaskMemFree(Some(folder.0.cast()));
        value
            .map(PathBuf::from)
            .map_err(|_| "Windows font directory is unavailable".into())
    }
}
pub(super) struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    families: Vec<String>,
    covered: BTreeMap<char, usize>,
}
pub(super) struct Raster {
    pub(super) pixels: RgbaImage,
    pub(super) logical_w: u32,
    pub(super) logical_h: u32,
    pub(super) left: i32,
    pub(super) top: i32,
}
impl Fonts {
    pub(super) fn open<'a>(texts: impl Iterator<Item = &'a str>) -> Result<Self, String> {
        let mut missing = BTreeSet::new();
        let mut utf16 = 0;
        for text in texts {
            utf16 += text.encode_utf16().count();
            if utf16 > 1024 * 1024 {
                return Err("Video text exceeds one million characters".into());
            }
            missing.extend(text.chars().filter(|c| visible(*c)));
        }
        if missing.len() > 8192 {
            return Err("Video text has more than 8192 distinct visible characters".into());
        }
        let folder = directory()?;
        let mut database = fontdb::Database::new();
        let mut families = Vec::new();
        let mut covered = BTreeMap::new();
        for name in [
            "segoeui.ttf",
            "msyh.ttc",
            "tahoma.ttf",
            "arial.ttf",
            "seguisym.ttf",
            "seguiemj.ttf",
            "simsun.ttc",
        ] {
            if missing.is_empty() {
                break;
            }
            let Ok(file) = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(folder.join(name))
            else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file()
                || meta.file_attributes() & 0x400 != 0
                || meta.len() > 64 * 1024 * 1024
            {
                continue;
            }
            let mut bytes = Vec::with_capacity(meta.len() as usize);
            if file
                .take(64 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.len() as u64 != meta.len()
            {
                continue;
            }
            let Ok(face) = ttf_parser::Face::parse(&bytes, 0) else {
                continue;
            };
            let matches = missing
                .iter()
                .copied()
                .filter(|&c| face.glyph_index(c).is_some_and(|i| i.0 != 0))
                .collect::<Vec<_>>();
            if matches.is_empty() {
                continue;
            }
            let ids = database.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
            let Some((&first, other)) = ids.split_first() else {
                continue;
            };
            for &id in other {
                database.remove_face(id);
            }
            let Some(family) = database
                .face(first)
                .and_then(|f| f.families.first())
                .map(|f| f.0.clone())
            else {
                continue;
            };
            let index = families.len();
            families.push(family);
            for c in matches {
                missing.remove(&c);
                covered.insert(c, index);
            }
        }
        if let Some(c) = missing.first() {
            return Err(format!(
                "No installed video font covers U+{:04X}",
                *c as u32
            ));
        }
        if let Some(primary) = families.first() {
            database.set_sans_serif_family(primary);
        }
        Ok(Self {
            system: FontSystem::new_with_locale_and_db("en-US".into(), database),
            cache: SwashCache::new(),
            families,
            covered,
        })
    }
    pub(super) fn raster(
        &mut self,
        text: &str,
        font: f32,
        max_width: f32,
        padding: (f32, f32),
        ink: Rgba<u8>,
        bg: Rgba<u8>,
    ) -> Result<Raster, String> {
        let clean = text.replace('\r', "");
        let count = clean.split('\n').count();
        let (px, py) = padding;
        if count > 256
            || !(1.0..=2000.).contains(&font)
            || !(1.0..=8192.).contains(&max_width)
            || !(0.0..=256.).contains(&px)
            || !(0.0..=256.).contains(&py)
        {
            return Err("Video text exceeds its layout bounds".into());
        }
        let mut buffer = Buffer::new_empty(Metrics::new(font, font * 1.3));
        buffer.set_wrap(Wrap::None);
        let base = Attrs::new().family(Family::SansSerif);
        let family_at = |c| self.covered.get(&c).copied();
        let mut spans = Vec::new();
        let mut start = 0;
        let mut last = 0;
        for (i, c) in clean.char_indices() {
            let family = family_at(c).unwrap_or(last);
            if family != last && i > start {
                spans.push((&clean[start..i], last));
                start = i;
            }
            last = family;
        }
        spans.push((&clean[start..], last));
        let rich = spans.into_iter().map(|(s, k)| {
            (
                s,
                self.families
                    .get(k)
                    .map(|f| Attrs::new().family(Family::Name(f)))
                    .unwrap_or_else(Attrs::new),
            )
        });
        buffer.set_rich_text(
            rich,
            &base,
            Shaping::Advanced,
            Some(cosmic_text::Align::Left),
        );
        buffer.shape_until_scroll(&mut self.system, false);
        let width = buffer.layout_runs().map(|r| r.line_w).fold(0f32, f32::max);
        if width > max_width {
            return Err("Video text exceeds the selected width. Wrap or shorten this text".into());
        }
        let logical_w = logical_dimension(width + 2. * px)?;
        let logical_h = logical_dimension(count as f32 * font * 1.3 + 2. * py)?;
        if u64::from(logical_w) * u64::from(logical_h) > 16_777_216 {
            return Err("Video text exceeds its safe pixel limit".into());
        }
        let mut min_x = 0;
        let mut min_y = 0;
        let mut max_x = logical_w as i32;
        let mut max_y = logical_h as i32;
        let mut glyphs = Vec::new();
        for run in buffer.layout_runs() {
            let dx = (logical_w as f32 - run.line_w) / 2.;
            let dy = py + font + run.line_i as f32 * font * 1.3;
            for g in run.glyphs {
                if g.glyph_id == 0
                    && run
                        .text
                        .get(g.start..g.end)
                        .is_some_and(|s| s.chars().any(visible))
                {
                    return Err("An original visible glyph could not be shaped".into());
                }
                let p = g.physical((dx, dy), 1.);
                if let Some(im) = self.cache.get_image(&mut self.system, p.cache_key) {
                    let x = p.x + im.placement.left;
                    let y = p.y - im.placement.top;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x + im.placement.width as i32);
                    max_y = max_y.max(y + im.placement.height as i32);
                    glyphs.push(p);
                }
            }
        }
        let width = (max_x - min_x) as u32;
        let height = (max_y - min_y) as u32;
        if width > 8192 || height > 8192 || u64::from(width) * u64::from(height) > 16_777_216 {
            return Err("Video text exceeds its safe pixel limit".into());
        }
        let mut pixels = RgbaImage::new(width, height);
        if bg[3] != 0 {
            for y in 0..logical_h {
                for x in 0..logical_w {
                    pixels.put_pixel(x + (-min_x) as u32, y + (-min_y) as u32, bg);
                }
            }
        }
        let color = Color::rgb(ink[0], ink[1], ink[2]);
        for p in glyphs {
            self.cache
                .with_pixels(&mut self.system, p.cache_key, color, |dx, dy, c| {
                    let (x, y) = (p.x + dx - min_x, p.y + dy - min_y);
                    if x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height {
                        let alpha = (u16::from(c.a()) * u16::from(ink[3]) / 255) as u8;
                        pixels.get_pixel_mut(x as u32, y as u32).blend(&Rgba([
                            c.r(),
                            c.g(),
                            c.b(),
                            alpha,
                        ]));
                    }
                });
        }
        Ok(Raster {
            pixels,
            logical_w,
            logical_h,
            left: -min_x,
            top: -min_y,
        })
    }
}

#[cfg(test)]
mod dimension_tests {
    use super::logical_dimension;

    #[::core::prelude::v1::test]
    fn video_text_dimensions_reject_nonfinite_negative_and_oversized_values() {
        assert_eq!(logical_dimension(0.).unwrap(), 1);
        assert_eq!(logical_dimension(1.01).unwrap(), 2);
        assert_eq!(logical_dimension(8192.).unwrap(), 8192);
        for value in [-0.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 8192.5] {
            assert!(logical_dimension(value).is_err());
        }
    }
}
