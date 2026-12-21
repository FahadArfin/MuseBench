//! Per-run Word colors. The Work document stores only literal six-digit RGB.
//! Highlight is a separate layer, so removing it reveals the original shading.
use serde::{Deserialize, Serialize};
use serde_json::Value;

const HIGHLIGHTS: [(&str, u32); 16] = [
    ("black", 0x000000),
    ("blue", 0x0000ff),
    ("cyan", 0x00ffff),
    ("green", 0x00ff00),
    ("magenta", 0xff00ff),
    ("red", 0xff0000),
    ("yellow", 0xffff00),
    ("white", 0xffffff),
    ("darkBlue", 0x000080),
    ("darkCyan", 0x008080),
    ("darkGreen", 0x008000),
    ("darkMagenta", 0x800080),
    ("darkRed", 0x800000),
    ("darkYellow", 0x808000),
    ("darkGray", 0x808080),
    ("lightGray", 0xc0c0c0),
];

pub fn word_highlight(name: &str) -> Option<u32> {
    HIGHLIGHTS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, rgb)| *rgb)
}
pub fn word_highlight_name(rgb: u32) -> Option<&'static str> {
    HIGHLIGHTS
        .iter()
        .find(|(_, v)| *v == rgb)
        .map(|(name, _)| *name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorField {
    Foreground,
    Highlight,
    Shading,
}
impl ColorField {
    pub(super) const ALL: [Self; 3] = [Self::Foreground, Self::Highlight, Self::Shading];
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Foreground => "color",
            Self::Highlight => "highlight",
            Self::Shading => "shading",
        }
    }
    pub(super) fn parse(self, value: &Value) -> Option<u32> {
        let raw = value.as_str()?.strip_prefix('#')?;
        if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let rgb = u32::from_str_radix(raw, 16).ok()?;
        self.valid(rgb).then_some(rgb)
    }
    fn valid(self, value: u32) -> bool {
        value <= 0xffffff && (self != Self::Highlight || word_highlight_name(value).is_some())
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredColors")]
pub struct RunColors {
    pub foreground: Option<u32>,
    pub highlight: Option<u32>,
    pub shading: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredColors {
    foreground: Option<u32>,
    highlight: Option<u32>,
    shading: Option<u32>,
}
impl TryFrom<StoredColors> for RunColors {
    type Error = &'static str;
    fn try_from(stored: StoredColors) -> Result<Self, Self::Error> {
        let colors = Self {
            foreground: stored.foreground,
            highlight: stored.highlight,
            shading: stored.shading,
        };
        for field in ColorField::ALL {
            if colors.get(field).is_some_and(|v| !field.valid(v)) {
                return Err("Invalid draft text color");
            }
        }
        Ok(colors)
    }
}

impl RunColors {
    pub fn from_run(run: &Value) -> Self {
        Self {
            foreground: ColorField::Foreground.parse(&run["color"]),
            highlight: ColorField::Highlight.parse(&run["highlight"]),
            shading: ColorField::Shading.parse(&run["shading"]),
        }
    }
    pub fn background(self) -> Option<u32> {
        self.highlight.or(self.shading)
    }
    pub fn get(self, field: ColorField) -> Option<u32> {
        match field {
            ColorField::Foreground => self.foreground,
            ColorField::Highlight => self.highlight,
            ColorField::Shading => self.shading,
        }
    }
    pub fn set(&mut self, field: ColorField, value: Option<u32>) -> bool {
        if value.is_some_and(|v| !field.valid(v)) {
            return false;
        }
        match field {
            ColorField::Foreground => self.foreground = value,
            ColorField::Highlight => self.highlight = value,
            ColorField::Shading => self.shading = value,
        }
        true
    }
    pub fn write(self, run: &mut Value) {
        for field in ColorField::ALL {
            if let Some(rgb) = self.get(field).filter(|v| field.valid(*v)) {
                run[field.key()] = format!("#{rgb:06X}").into();
            } else if let Some(map) = run.as_object_mut() {
                map.remove(field.key());
            }
        }
    }
}

#[test]
fn color_layers_round_trip_and_reject_invalid_recovery_values() {
    for (name, rgb) in HIGHLIGHTS {
        assert_eq!(word_highlight_name(rgb), Some(name));
        assert_eq!(word_highlight(name), Some(rgb));
    }
    let mut run =
        serde_json::json!({"text":"abc","bold":true,"highlight":"#FFFF00","shading":"#012345"});
    let mut colors = RunColors::from_run(&run);
    assert_eq!(colors.background(), Some(0xffff00));
    assert!(colors.set(ColorField::Highlight, None));
    assert_eq!(colors.background(), Some(0x012345));
    assert!(!colors.set(ColorField::Highlight, Some(0x123456)));
    colors.write(&mut run);
    assert_eq!(
        run,
        serde_json::json!({"text":"abc","bold":true,"shading":"#012345"})
    );
    assert!(serde_json::from_str::<RunColors>(r#"{"foreground":16777216}"#).is_err());
    assert!(serde_json::from_str::<RunColors>(r#"{"highlight":42}"#).is_err());
}
