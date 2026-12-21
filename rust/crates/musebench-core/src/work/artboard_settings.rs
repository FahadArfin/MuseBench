use serde_json::Value;
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Boards {
    #[default]
    Active,
    One(String),
    All,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub boards: Boards,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub quality: u8,
    pub motion_fps: Option<u32>,
    pub video: super::video_export::VideoOptions,
    pub transparent: bool,
    pub background: String,
    pub dpi: u32,
    pub margin: u32,
    pub bleed: u32,
    pub crop_marks: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            boards: Boards::Active,
            width: None,
            height: None,
            quality: 90,
            motion_fps: None,
            video:Default::default(),
            transparent: false,
            background: "#ffffff".into(),
            dpi: 144,
            margin: 0,
            bleed: 0,
            crop_marks: false,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    AlphaRaster,
    OpaqueRaster,
    Pdf,
}
pub struct Sheet<'a> {
    pub width: u32,
    pub height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub dpi: u32,
    pub bleed: u32,
    pub margin: u32,
    pub marks: bool,
    pub background: &'a str,
    pub surface: &'a str,
}
impl Options {
    pub fn selection<'a>(
        &self,
        data: &'a Value,
        pdf: bool,
    ) -> Result<Vec<&'a Value>, &'static str> {
        let boards = data["artboards"]
            .as_array()
            .filter(|b| !b.is_empty() && b.len() <= 100)
            .ok_or("Missing saved artboards")?;
        match &self.boards {
            Boards::All if pdf => Ok(boards.iter().collect()),
            Boards::All => Err("Select one artboard for an image export"),
            Boards::Active => Ok(vec![
                super::artboard_export::active(data).ok_or("The active artboard is unavailable")?,
            ]),
            Boards::One(id) => Ok(vec![
                boards
                    .iter()
                    .find(|b| b["id"] == id.as_str())
                    .ok_or("The selected artboard is unavailable")?,
            ]),
        }
    }
    pub fn sheet<'a>(
        &'a self,
        board: &'a Value,
        format: Target,
    ) -> Result<Sheet<'a>, &'static str> {
        let source_w = board["width"].as_f64().ok_or("Missing artboard width")?;
        let source_h = board["height"].as_f64().ok_or("Missing artboard height")?;
        let (width, height) = if format == Target::Pdf && self.boards == Boards::All {
            (source_w, source_h)
        } else {
            (
                self.width.map(f64::from).unwrap_or(source_w),
                self.height.map(f64::from).unwrap_or(source_h),
            )
        };
        if width < 1. || height < 1. || width > 16384. || height > 16384. {
            return Err("Unsupported artboard dimensions");
        }
        if format != Target::Pdf
            && (width > 12000. || height > 12000. || width * height > 24_000_000.)
        {
            return Err("Choose artboard dimensions up to 12000 pixels and 24 megapixels");
        }
        let (width, height) = ((width + 0.5).floor() as u32, (height + 0.5).floor() as u32);
        if format != Target::Pdf && u64::from(width) * u64::from(height) > 24_000_000 {
            return Err("Choose artboard dimensions up to 12000 pixels and 24 megapixels");
        }
        let (dpi, bleed, margin, marks) = if format == Target::Pdf {
            (self.dpi, self.bleed, self.margin, self.crop_marks)
        } else {
            (96, 0, 0, false)
        };
        if !(36..=1200).contains(&dpi) || bleed > 2048 || margin > 2048 {
            return Err(
                "Choose a print resolution of 36 to 1200 DPI and margins and bleed up to 2048 pixels",
            );
        }
        if marks && bleed + margin == 0 {
            return Err("Add bleed or a margin for visible crop marks");
        }
        if !(10..=100).contains(&self.quality) {
            return Err("Choose an image quality from 10 to 100 percent");
        }
        let p = 2 * (bleed + margin);
        let (ow, oh) = (width + p, height + p);
        if ow > 16384 || oh > 16384 || u64::from(ow) * u64::from(oh) > 64_000_000 {
            return Err("Export exceeds the 64-megapixel artboard limit");
        }
        let color = board["background"]
            .as_str()
            .ok_or("Missing artboard background")?;
        let surface = if format == Target::AlphaRaster && self.transparent {
            "transparent"
        } else {
            color
        };
        let background = if format == Target::OpaqueRaster {
            if self.background.len() != 7
                || !self.background.starts_with('#')
                || !self.background[1..].bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err("Choose an opaque #RRGGBB JPEG background");
            }
            self.background.as_str()
        } else {
            surface
        };
        Ok(Sheet {
            width,
            height,
            output_width: ow,
            output_height: oh,
            dpi,
            bleed,
            margin,
            marks,
            background,
            surface,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn raster_limit_uses_rounded_output_dimensions() {
        let board = json!({"width":3999.5,"height":6000.5,"background":"#ffffff"});
        assert!(Options::default().sheet(&board, Target::AlphaRaster).is_err());
        let boundary = json!({"width":4000.0,"height":6000.0,"background":"#ffffff"});
        assert!(Options::default().sheet(&boundary, Target::AlphaRaster).is_ok());
        assert!(Options::default().sheet(&board, Target::Pdf).is_ok());
    }
}
