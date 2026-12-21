//! Original non-destructive image controls, limited to the active Design/Image artboard.
use super::super::super::{image, json::js_stringify};
use serde_json::{json, Value};
#[path = "creative_image_preview.rs"]
pub mod preview;
#[path = "creative_image_selection.rs"]
pub mod selection;

pub const FIELDS: [&str; 7] = [
    "Crop x (%)",
    "Crop y (%)",
    "Crop width (%)",
    "Crop height (%)",
    "Brightness",
    "Contrast",
    "Saturation",
];
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub numbers: [f64; 7],
    pub flip_x: bool,
    pub flip_y: bool,
    pub cover: bool,
    pub mask: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            numbers: [0., 0., 100., 100., 0., 1., 1.],
            flip_x: false,
            flip_y: false,
            cover: false,
            mask: 0,
        }
    }
}
impl Settings {
    /// Rotate the cropped image inside its existing frame by half a turn.
    /// The original raster and crop coordinates remain unchanged.
    pub fn rotate_image_180(&mut self) {
        self.flip_x = !self.flip_x;
        self.flip_y = !self.flip_y;
    }
    pub fn read(node: &Value) -> Option<Self> {
        if node["type"] != "image" {
            return None;
        }
        let normalized = image::call("adjustImage", &[node.clone(), json!({})]).ok()?;
        let a = &normalized["image"];
        let c = &a["crop"];
        Some(Self {
            numbers: [
                c["x"].as_f64()? * 100.,
                c["y"].as_f64()? * 100.,
                c["width"].as_f64()? * 100.,
                c["height"].as_f64()? * 100.,
                a["brightness"].as_f64()?,
                a["contrast"].as_f64()?,
                a["saturation"].as_f64()?,
            ],
            flip_x: a["flipX"].as_bool()?,
            flip_y: a["flipY"].as_bool()?,
            cover: a["fit"] == "cover",
            mask: match a["mask"].as_str()? {
                "none" => 0,
                "ellipse" => 1,
                "rounded" => 2,
                _ => return None,
            },
        })
    }
    pub fn valid(&self) -> bool {
        let [x, y, w, h, b, c, s] = self.numbers;
        self.numbers.iter().all(|v| v.is_finite())
            && x >= 0.
            && y >= 0.
            && w > 0.
            && h > 0.
            && x + w <= 100.0001
            && y + h <= 100.0001
            && (-1. ..=1.).contains(&b)
            && (0. ..=2.).contains(&c)
            && (0. ..=2.).contains(&s)
            && self.mask <= 2
    }
    fn patch(&self) -> Value {
        let [x, y, w, h, b, c, s] = self.numbers;
        json!({"crop":{"x":x/100.,"y":y/100.,"width":w/100.,"height":h/100.},"brightness":b,"contrast":c,"saturation":s,"flipX":self.flip_x,"flipY":self.flip_y,"fit":if self.cover{"cover"}else{"contain"},"mask":(["none","ellipse","rounded"][self.mask as usize])})
    }
}
#[derive(Clone, Debug)]
pub enum Change {
    Set(Settings),
    Reset,
    Relink { asset: String, hash: String, settings: Settings },
}
impl Change {
    pub fn replacement(&self) -> Option<(&str, &str)> {
        match self {
            Self::Relink { asset, hash, .. } => Some((asset, hash)),
            _ => None,
        }
    }
    pub fn permitted(&self, before: &Settings) -> bool {
        match self {
            Self::Set(s) => s.valid() && s != before,
            Self::Reset => before != &Settings::default(),
            Self::Relink { asset, hash, settings } => {
                settings.valid()
                    && !asset.is_empty()
                    && hash.len() == 64
                    && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }
        }
    }
    /// A relink is scoped to a project asset on this revision. Only the selected
    /// node changes, even when other layers still refer to the same original.
    pub(crate) fn apply_image(&self, doc: &mut Value, surface: &str, id: &str) -> Option<()> {
        let kind = doc["kind"].as_str()?.to_owned();
        let Self::Relink { asset, hash, settings } = self else {
            return self.apply(&kind, &mut doc["data"], surface, id);
        };
        // Relinking and optional adjustments must succeed together: a rejected
        // draft must not leave the asset changed in the caller's document.
        let mut candidate = doc.clone();
        let before = preview::relink(&mut candidate, surface, id, asset, hash)?;
        if !self.permitted(&before) {
            return None;
        }
        // Preserve the exact original image object (including absence of defaults)
        // unless the same draft also contains explicit adjustment edits.
        if &before != settings {
            Self::Set(settings.clone()).apply(&kind, &mut candidate["data"], surface, id)?;
        }
        *doc = candidate;
        Some(())
    }
    pub(super) fn apply(
        &self,
        kind: &str,
        data: &mut Value,
        surface: &str,
        id: &str,
    ) -> Option<()> {
        if !matches!(kind, "design" | "image")
            || data["activeArtboardId"]
                .as_str()
                .or_else(|| data["artboards"][0]["id"].as_str())
                != Some(surface)
        {
            return None;
        }
        let board = data["artboards"]
            .as_array_mut()?
            .iter_mut()
            .find(|b| b["id"] == surface)?;
        let node = board["nodes"]
            .as_array_mut()?
            .iter_mut()
            .find(|n| n["id"] == id)?;
        if node["locked"] == true
            || node["hidden"] == true
            || !self.permitted(&Settings::read(node)?)
        {
            return None;
        }
        let next = match self {
            Self::Set(s) => {
                let before = Settings::read(node)?;
                let normalized = image::call("adjustImage", &[node.clone(), json!({})]).ok()?;
                let mut patch = s.patch();
                // Percentage display conversion must not round untouched source crop
                // coordinates when the user changes only fit, flips or appearance.
                for (i, key) in ["x", "y", "width", "height"].into_iter().enumerate() {
                    if s.numbers[i] == before.numbers[i] {
                        patch["crop"][key] = normalized["image"]["crop"][key].clone();
                    }
                }
                image::call("adjustImage", &[node.clone(), patch])
            }
            Self::Reset => image::call("resetImage", &[node.clone()]),
            Self::Relink { .. } => return None, // Requires the full document and its assets.
        }
        .ok()?;
        *node = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_relink_leaves_document_unchanged() {
        let node = json!({"id":"photo","type":"image","assetId":"original","x":0,"y":0,"width":20,"height":20,"rotation":0,"opacity":1,"locked":false,"hidden":false});
        let mut doc = json!({"kind":"image","data":{"activeArtboardId":"board","artboards":[{"id":"board","nodes":[node]}]},"assets":[{"id":"original"},{"id":"replacement","hash":"bad","mediaType":"image/png"}]});
        let original = doc.clone();
        // Prove the relink reaches the mutation point before the invalid hash
        // rejects the change; otherwise this regression test could pass early.
        let mut probe = doc.clone();
        assert!(preview::relink(&mut probe, "board", "photo", "replacement", "bad").is_some());
        assert_eq!(probe["data"]["artboards"][0]["nodes"][0]["assetId"], "replacement");
        let change = Change::Relink { asset:"replacement".into(), hash:"bad".into(), settings:Settings::default() };
        assert!(change.apply_image(&mut doc, "board", "photo").is_none());
        assert_eq!(doc, original);
    }
    #[test]
    fn design_image_adjustments_preserve_original_crop_bits() {
        let crop = json!({"x":0.007021063189568706,"y":0.125,"width":0.5,"height":0.5});
        let n = json!({"id":"photo","type":"image","assetId":"original","x":0,"y":0,"width":20,"height":20,"rotation":0,"opacity":1,"locked":false,"hidden":false,"image":{"crop":crop}});
        let mut settings = Settings::read(&n).unwrap();
        settings.cover = true;
        let mut data = json!({"activeArtboardId":"board","artboards":[{"id":"board","nodes":[n]}]});
        Change::Set(settings)
            .apply("design", &mut data, "board", "photo")
            .unwrap();
        assert_eq!(data["artboards"][0]["nodes"][0]["image"]["crop"], crop);
        assert_eq!(data["artboards"][0]["nodes"][0]["image"]["fit"], "cover");
    }
    #[test]
    fn half_turn_is_persisted_as_both_flips_without_changing_crop_or_asset() {
        let crop=json!({"x":0.125,"y":0.2,"width":0.5,"height":0.6});
        let node=json!({"id":"photo","type":"image","assetId":"original","x":0,"y":0,"width":20,"height":20,"rotation":0,"opacity":1,"locked":false,"hidden":false,"image":{"crop":crop}});
        let mut settings=Settings::read(&node).unwrap();
        let original=settings.clone();
        settings.rotate_image_180();
        let mut data=json!({"activeArtboardId":"board","artboards":[{"id":"board","width":20,"height":20,"background":"#ffffff","nodes":[node]}]});
        Change::Set(settings.clone()).apply("image",&mut data,"board","photo").unwrap();
        let saved=&data["artboards"][0]["nodes"][0];
        assert_eq!(saved["assetId"],"original");
        assert_eq!(saved["image"]["crop"],crop);
        assert_eq!(saved["image"]["flipX"],true);
        assert_eq!(saved["image"]["flipY"],true);
        assert_eq!(Settings::read(saved).unwrap(),settings);
        let output=crate::work::document_print::source::Saved {
            document:json!({"kind":"image","data":data,"assets":[{"id":"original","width":20,"height":20}]}),
            assets:std::collections::BTreeMap::from([("original".into(),crate::work::document_print::source::Media {
                name:"original.png".into(),media_type:"image/png".into(),bytes:vec![1,2,3],
            })]),
        };
        let (_,frame)=preview::Frame::selected(&output.document,"board","photo").unwrap();
        let before=frame.project(&original).unwrap().source(0.25,0.3).unwrap();
        let after=frame.project(&settings).unwrap().source(0.75,0.7).unwrap();
        assert!((before[0]-after[0]).abs()<1e-12 && (before[1]-after[1]).abs()<1e-12);
        let markup=crate::work::artboard_export::prepare(&output,false,|_|"fixture".into(),String::new).unwrap().html;
        assert!(markup.contains("transform:scale(-1,-1)"));
        settings.rotate_image_180();
        assert_eq!(settings,original);
    }
}
