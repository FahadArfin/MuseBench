use super::{controls::Controls, insert::TextTarget, surfaces};
use crate::work::{blocks, WorkContext};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub enum Target {
    Scene(String),
    DocumentAfter(Option<String>),
    ChangeBlock(String),
}
#[derive(Clone, Debug)]
pub struct Place {
    pub asset: String,
    pub hash: String,
    pub target: Target,
}
impl Place {
    pub fn reviewed(&self, surfaces: &[TextTarget], controls: &Controls) -> bool {
        match &self.target {
            Target::Scene(id) => surfaces.iter().any(|s| s.id == *id),
            Target::DocumentAfter(after) => controls.document.as_ref().is_some_and(|view| {
                after
                    .as_ref()
                    .is_none_or(|id| view.blocks.iter().any(|b| b.id == *id))
            }),
            Target::ChangeBlock(id) => controls
                .document
                .as_ref()
                .is_some_and(|view| view.blocks.iter().any(|b| b.id == *id && b.kind == "image")),
        }
    }
    pub fn ids(&self) -> usize {
        usize::from(!matches!(self.target, Target::ChangeBlock(_)))
    }

    pub(super) fn apply(&self, doc: &mut Value, ids: Vec<String>) -> Option<()> {
        let assets = doc["assets"].as_array()?;
        let mut images = assets.iter().filter(|a| {
            a["mediaType"]
                .as_str()
                .is_some_and(|s| s.starts_with("image/"))
        });
        let first = images.clone().next().and_then(|a| a["id"].as_str()) == Some(&self.asset);
        let asset = images.find(|a| a["id"] == self.asset && a["hash"] == self.hash)?;
        if !matches!(
            asset["mediaType"].as_str(),
            Some("image/png" | "image/jpeg" | "image/webp")
        ) {
            return None;
        }
        let alt = asset["name"].as_str()?.to_owned();
        let kind = doc["kind"].as_str()?.to_owned();
        let data = &mut doc["data"];
        let mut ctx = WorkContext {
            now: String::new(),
            ids,
            next_id: 0,
        };
        match &self.target {
            Target::Scene(target) => {
                let id = ctx.take_id().ok()?;
                let key = surfaces(&kind)?;
                let mut node = match kind.as_str() {
                    "slides" => {
                        let theme = &data["theme"];
                        let prop = |k: &str, fallback: &str| {
                            theme[k]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(fallback)
                                .to_owned()
                        };
                        json!({"id":id,"type":"image","x":60,"y":140,"width":320,"height":200,"rotation":0,"opacity":1,"locked":false,"hidden":false,"style":{"fontFamily":prop("fontFamily","Arial"),"fontSize":28,"color":prop("color","#172033"),"fill":prop("accent","#5168E8")}})
                    }
                    "motion" => {
                        json!({"id":id,"type":"image","assetId":self.asset,"x":80,"y":80,"width":320,"height":240,"rotation":0,"opacity":1,"locked":false,"hidden":false})
                    }
                    "design" | "image" => {
                        if data["activeArtboardId"]
                            .as_str()
                            .or_else(|| data[key][0]["id"].as_str())
                            != Some(target)
                        {
                            return None;
                        }
                        json!({"id":id,"type":"image","x":64,"y":64,"width":240,"height":180,"rotation":0,"opacity":1,"locked":false,"hidden":false})
                    }
                    _ => return None,
                };
                node["assetId"] = json!(self.asset);
                let surface = data[key]
                    .as_array_mut()?
                    .iter_mut()
                    .find(|s| s["id"] == *target)?;
                if !super::insert::accepts(&kind, surface) {
                    return None;
                }
                surface["nodes"].as_array_mut()?.push(node);
            }
            target => {
                if kind != "document" {
                    return None;
                }
                let op = match target {
                    Target::DocumentAfter(after) if first => {
                        let page = &data["page"];
                        let width = (page["width"].as_f64()?
                            - page["marginLeft"].as_f64()?
                            - page["marginRight"].as_f64()?)
                        .min(320.);
                        let width: Value = serde_json::from_str(&crate::work::json::js_stringify(&json!(width)).ok()?).ok()?;
                        let mut op = json!({"type":"insertBlock","block":{"id":ctx.take_id().ok()?,"type":"image","assetId":self.asset,"width":width,"height":180,"alt":alt}});
                        if let Some(id) = after {
                            op["afterId"] = json!(id);
                        }
                        op
                    }
                    Target::ChangeBlock(id) => {
                        let mut block = data["blocks"]
                            .as_array()?
                            .iter()
                            .find(|b| {
                                b["id"] == *id && b["type"] == "image" && b["assetId"] != self.asset
                            })?
                            .clone();
                        block["assetId"] = json!(self.asset);
                        json!({"type":"replaceBlock","blockId":id,"block":block})
                    }
                    _ => return None,
                };
                let next =
                    blocks::call("applyDocumentOperation", &[data.clone(), op], &mut ctx).ok()?;
                blocks::pagination::paginate(&next).ok()?;
                *data = next;
            }
        }
        Some(())
    }
}
