//! Navigation over a reviewed saved deck. Audience descriptors never carry notes or scene data.
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Physical audience viewport; bounds include UHD/DCI 4K in either orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    width: u32,
    height: u32,
}
impl Viewport {
    pub const PNG_LIMIT: usize = 48 * 1024 * 1024;
    pub fn new(width: u32, height: u32) -> Result<Self, &'static str> {
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || u64::from(width) * u64::from(height) > 4096 * 2160
        {
            return Err("Choose an audience viewport up to 4K");
        }
        Ok(Self { width, height })
    }
    pub fn width(self) -> u32 {
        self.width
    }
    pub fn height(self) -> u32 {
        self.height
    }
    pub fn fit(self, width: f64, height: f64) -> Result<(u32, u32), &'static str> {
        if !width.is_finite()
            || !height.is_finite()
            || !(72.0..=10000.0).contains(&width)
            || !(72.0..=10000.0).contains(&height)
        {
            return Err("Invalid saved slide dimensions");
        }
        let scale = (f64::from(self.width) / width).min(f64::from(self.height) / height);
        Ok((
            (width * scale).round().clamp(1., f64::from(self.width)) as u32,
            (height * scale).round().clamp(1., f64::from(self.height)) as u32,
        ))
    }
    /// Only a single notes-redacted, visible source surface may enter an audience renderer.
    pub fn board(self, doc: &Value, id: &str) -> Result<Value, &'static str> {
        if doc["kind"] != "slides" {
            return Err("Audience playback requires slides");
        }
        let slides = doc["data"]["slides"]
            .as_array()
            .filter(|v| v.len() == 1)
            .ok_or("Audience source must contain one visible slide")?;
        let slide = &slides[0];
        if slide["id"] != id
            || slide["hidden"] == true
            || slide["notes"] != ""
            || slide["nodes"]
                .as_array()
                .ok_or("Missing audience nodes")?
                .iter()
                .any(|n| n["hidden"] == true)
        {
            return Err("Audience source contains private or hidden content");
        }
        self.fit(
            doc["data"]["width"].as_f64().ok_or("Missing slide width")?,
            doc["data"]["height"]
                .as_f64()
                .ok_or("Missing slide height")?,
        )?;
        Ok(
            serde_json::json!({"id":slide["id"],"name":slide["name"],"width":doc["data"]["width"],"height":doc["data"]["height"],"background":slide["background"],"nodes":slide["nodes"]}),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slide {
    pub source_index: usize,
    pub id: String,
    pub name: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Previous,
    Next,
    First,
    Last,
}
#[derive(Clone)]
pub struct Deck {
    item: String,
    revision: u64,
    width: f64,
    height: f64,
    slides: Vec<Slide>,
    position: usize,
    digest: [u8; 32],
}
fn digest(doc: &Value) -> Result<[u8; 32], &'static str> {
    let bytes = serde_json::to_vec(doc).map_err(|_| "Invalid saved deck")?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("Saved deck exceeds its source bound");
    }
    Ok(Sha256::digest(bytes).into())
}
impl Deck {
    /// Source has already passed the original Work document validator and revision checks.
    pub fn from_saved(doc: &Value, start_source_index: usize) -> Result<Self, &'static str> {
        if doc["version"] != 2 || doc["kind"] != "slides" {
            return Err("A saved slide deck is required");
        }
        let item = doc["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Missing deck identity")?
            .to_owned();
        let revision = doc["revision"].as_u64().ok_or("Missing deck revision")?;
        let size = |key: &str| {
            doc["data"][key]
                .as_f64()
                .filter(|n| n.is_finite() && (72.0..=10000.0).contains(n))
                .ok_or("Invalid slide dimensions")
        };
        let width = size("width")?;
        let height = size("height")?;
        let all = doc["data"]["slides"]
            .as_array()
            .filter(|s| !s.is_empty() && s.len() <= 500)
            .ok_or("Invalid saved slide count")?;
        let mut ids = std::collections::BTreeSet::new();
        let mut slides = Vec::new();
        for (source_index, slide) in all.iter().enumerate() {
            let id = slide["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Missing slide identity")?;
            if !ids.insert(id) {
                return Err("Duplicate slide identity");
            }
            if slide["hidden"] == true {
                continue;
            }
            slides.push(Slide {
                source_index,
                id: id.to_owned(),
                name: slide["name"]
                    .as_str()
                    .ok_or("Missing slide name")?
                    .to_owned(),
            });
        }
        if slides.is_empty() {
            return Err("Presentation requires at least one visible slide");
        }
        let position = slides
            .iter()
            .position(|s| s.source_index >= start_source_index)
            .unwrap_or(slides.len() - 1);
        Ok(Self {
            item,
            revision,
            width,
            height,
            slides,
            position,
            digest: digest(doc)?,
        })
    }
    pub fn matches_saved(&self, doc: &Value) -> bool {
        digest(doc).is_ok_and(|value| value == self.digest)
    }
    pub fn item(&self) -> &str {
        &self.item
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn width(&self) -> f64 {
        self.width
    }
    pub fn height(&self) -> f64 {
        self.height
    }
    pub fn position(&self) -> usize {
        self.position
    }
    pub fn count(&self) -> usize {
        self.slides.len()
    }
    pub fn current(&self) -> &Slide {
        &self.slides[self.position]
    }
    pub fn previous(&self) -> Option<&Slide> {
        self.position.checked_sub(1).map(|i| &self.slides[i])
    }
    pub fn next(&self) -> Option<&Slide> {
        self.slides.get(self.position + 1)
    }
    pub fn slide(&self, source_index: usize) -> Option<&Slide> {
        self.slides.iter().find(|s| s.source_index == source_index)
    }
    pub fn navigate(&mut self, action: Navigation) -> bool {
        let before = self.position;
        self.position = match action {
            Navigation::Previous => self.position.saturating_sub(1),
            Navigation::Next => (self.position + 1).min(self.slides.len() - 1),
            Navigation::First => 0,
            Navigation::Last => self.slides.len() - 1,
        };
        before != self.position
    }
    pub fn select_source(&mut self, index: usize) -> Result<(), &'static str> {
        self.position = self
            .slides
            .iter()
            .position(|s| s.source_index == index)
            .ok_or("A hidden or unknown slide cannot be presented")?;
        Ok(())
    }
}
