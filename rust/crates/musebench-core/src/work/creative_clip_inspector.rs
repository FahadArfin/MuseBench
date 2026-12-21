use super::{Clip, Timeline};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Duck {
    pub track: String,
    pub amount: f64,
    pub attack: u32,
    pub release: u32,
}
impl Duck {
    pub fn read(audio: &Value) -> Result<Option<Self>, &'static str> {
        let object = audio.as_object().ok_or("audio must be an object")?;
        let Some(v) = object.get("ducking") else {
            return Ok(None);
        };
        let field = |key: &str| v.get(key).ok_or("missing ducking field");
        Ok(Some(Self {
            track: field("sidechainTrackId")?.as_str().ok_or("invalid ducking track")?.to_owned(),
            amount: field("amount")?.as_f64().ok_or("invalid ducking amount")?,
            attack: field("attack")?.as_u64().and_then(|n| n.try_into().ok()).ok_or("invalid ducking attack")?,
            release: field("release")?.as_u64().and_then(|n| n.try_into().ok()).ok_or("invalid ducking release")?,
        }))
    }
    pub(super) fn json(&self) -> Value {
        json!({"sidechainTrackId":self.track,"amount":self.amount,"attack":self.attack,"release":self.release})
    }
}

#[derive(Debug)]
pub enum Setting {
    Position { x: f64, y: f64 },
    Crop([f64; 4]),
    X(f64),
    Y(f64),
    FadeIn(u32),
    FadeOut(u32),
    Fades { fade_in: u32, fade_out: u32 },
    Duck(Option<Duck>),
}
impl Setting {
    pub(super) fn permitted(&self, c: &Clip, t: &Timeline) -> bool {
        let audio = matches!(c.kind.as_str(), "audio" | "video");
        match self {
            Self::Position { x, y } => c.kind != "audio" && (c.x != *x || c.y != *y)
                && (-32768.0..=32768.).contains(x) && (-32768.0..=32768.).contains(y),
            Self::Crop(edges) => {
                c.kind != "audio"
                    && edges != &c.crop
                    && edges.iter().all(|e| (0.0..=0.99).contains(e))
                    && edges[0] + edges[2] < 1.
                    && edges[1] + edges[3] < 1.
            }
            Self::X(v) => c.kind != "audio" && (-32768.0..=32768.).contains(v) && c.x != *v,
            Self::Y(v) => c.kind != "audio" && (-32768.0..=32768.).contains(v) && c.y != *v,
            Self::FadeIn(v) => audio && *v <= c.duration && *v != c.fade_in,
            Self::FadeOut(v) => audio && *v <= c.duration && *v != c.fade_out,
            Self::Fades { fade_in, fade_out } => audio
                && *fade_in <= c.duration && *fade_out <= c.duration
                && (*fade_in, *fade_out) != (c.fade_in, c.fade_out),
            Self::Duck(value) => {
                audio
                    && c.duck != *value
                    && value.as_ref().is_none_or(|v| {
                        (0.0..=1.0).contains(&v.amount)
                            && v.attack <= i32::MAX as u32
                            && v.release <= i32::MAX as u32
                            && v.track != c.track
                            && t.track(&v.track).is_some()
                    })
            }
        }
    }
    pub(super) fn patch(&self) -> Option<Value> {
        Some(match self {
            Self::Position { x, y } => json!({"transform":{"x":x,"y":y}}),
            Self::Crop([left, top, right, bottom]) => {
                json!({"transform":{"crop":{"left":left,"top":top,"right":right,"bottom":bottom}}})
            }
            Self::X(v) => json!({"transform":{"x":v}}),
            Self::Y(v) => json!({"transform":{"y":v}}),
            Self::FadeIn(v) => json!({"audio":{"fadeIn":v}}),
            Self::FadeOut(v) => json!({"audio":{"fadeOut":v}}),
            Self::Fades { fade_in, fade_out } => json!({"audio":{"fadeIn":fade_in,"fadeOut":fade_out}}),
            Self::Duck(Some(v)) => json!({"audio":{"ducking":v.json()}}),
            Self::Duck(None) => return None,
        })
    }
}
