use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub enum Field {
    FontSize,
    SafeArea,
    Position,
    Color,
    Background,
}

impl Field {
    pub const ALL: [Self; 5] = [
        Self::FontSize,
        Self::SafeArea,
        Self::Position,
        Self::Color,
        Self::Background,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::FontSize => "Caption font size",
            Self::SafeArea => "Caption safe area (%)",
            Self::Position => "Caption position (top, center, bottom)",
            Self::Color => "Caption color",
            Self::Background => "Caption background",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::FontSize => "fontSize",
            Self::SafeArea => "safeArea",
            Self::Position => "position",
            Self::Color => "color",
            Self::Background => "background",
        }
    }
    pub fn current(self, style: &Value) -> Option<String> {
        let value = &style[self.key()];
        Some(match self {
            Self::FontSize => value.as_f64()?.to_string(),
            Self::SafeArea => (value.as_f64()? * 100.).to_string(),
            _ => value.as_str()?.into(),
        })
    }
    pub fn parse(self, text: &str) -> Option<Value> {
        let s = text.trim();
        match self {
            Self::FontSize | Self::SafeArea => {
                let n = s.parse::<f64>().ok()?;
                let value=match self {
                    Self::FontSize if (8.0..=300.).contains(&n) => n,
                    Self::SafeArea if (0.0..=40.).contains(&n) => n / 100.,
                    _ => return None,
                };
                Some(if value.fract()==0. {json!(value as u32)} else {json!(value)})
            }
            Self::Position if matches!(s, "top" | "center" | "bottom") => Some(json!(s)),
            Self::Color | Self::Background
                if matches!(s.len(), 7 | 9)
                    && s.starts_with('#')
                    && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) =>
            {
                Some(json!(s))
            }
            _ => None,
        }
    }
}
