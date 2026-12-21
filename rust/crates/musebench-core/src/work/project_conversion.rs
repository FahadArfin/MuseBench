//! Original editable Work project conversions. The profile owner installs newly owned media.
use super::{captions, validate_work_document, video, WorkContext};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
#[path = "project_conversion_slides.rs"]
mod slides;

type Result<T> = std::result::Result<T, &'static str>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Slides,
    Design,
    Motion,
    Video,
}
impl Target {
    pub fn allowed(kind: &str) -> &'static [Self] {
        match kind {
            "document" => &[Self::Slides],
            "slides" => &[Self::Design, Self::Motion, Self::Video],
            "design" | "image" => &[Self::Motion],
            _ => &[],
        }
    }
    pub fn kind(self) -> &'static str {
        match self {
            Self::Slides => "slides",
            Self::Design => "design",
            Self::Motion => "motion",
            Self::Video => "video",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Slides => "Presentation",
            Self::Design => "Poster",
            Self::Motion => "Motion",
            Self::Video => "Video",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Options {
    pub target: Target,
    pub copy_media: bool,
    pub classic: bool,
    pub selected: BTreeSet<String>,
}
pub struct Converted {
    pub document: Value,
    pub report: Value,
}
pub fn sources(doc: &Value) -> Result<Vec<(String, String)>> {
    source_rows(doc)?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            Ok((
                string(v, "id")?.to_owned(),
                v["name"].as_str().map(str::to_owned).unwrap_or_else(|| {
                    format!("Block {} · {}", i + 1, v["type"].as_str().unwrap_or(""))
                }),
            ))
        })
        .collect()
}
fn source_rows(doc: &Value) -> Result<&[Value]> {
    let key = match doc["kind"].as_str() {
        Some("document") => "blocks",
        Some("slides") => "slides",
        Some("design" | "image") => "artboards",
        _ => return Err("This project has no editable copy format"),
    };
    doc["data"][key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or("Missing source content")
}
fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or("Invalid saved source text")
}
fn cut(s: &str, n: usize) -> Result<String> {
    String::from_utf16(&s.encode_utf16().take(n).collect::<Vec<_>>())
        .map_err(|_| "The original conversion boundary divides a Unicode character")
}
struct Build<'a> {
    source: &'a Value,
    opt: &'a Options,
    next: &'a mut dyn FnMut() -> Option<String>,
    assets: Vec<Value>,
    seen: BTreeSet<String>,
    losses: Vec<String>,
    attributions: Vec<String>,
}
impl Build<'_> {
    fn id(&mut self) -> Result<String> {
        (self.next)().ok_or("Could not allocate converted identity")
    }
    fn loss(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.losses.contains(&s) {
            self.losses.push(s);
        }
    }
    fn media(&mut self, id: &str) -> Result<Option<String>> {
        if !self.opt.copy_media {
            self.loss(format!(
                "Media {id} omitted because media copying is disabled."
            ));
            return Ok(None);
        }
        let a = self.source["assets"]
            .as_array()
            .and_then(|r| r.iter().find(|a| a["id"] == id))
            .ok_or("The referenced source media is missing")?;
        if self.seen.insert(id.into()) {
            let mut a = a.clone();
            a["origin"] = "converted".into();
            self.assets.push(a);
        }
        // Retain the authentic source ID until the local controller copies the held bytes into a fresh catalog.
        Ok(Some(id.into()))
    }
    fn nodes(&mut self, surface: &Value) -> Result<Vec<Value>> {
        let mut result = Vec::new();
        let mut groups = BTreeMap::<String, String>::new();
        for n in surface["nodes"]
            .as_array()
            .ok_or("Missing source objects")?
        {
            let mut copy = n.clone();
            copy["id"] = self.id()?.into();
            copy.as_object_mut()
                .ok_or("Invalid object")?
                .remove("sourceId");
            if let Some(g) = n["groupId"].as_str() {
                if !groups.contains_key(g) {
                    groups.insert(g.into(), self.id()?);
                }
                copy["groupId"] = groups[g].clone().into();
            }
            if let Some(id) = n["assetId"].as_str() {
                let Some(id) = self.media(id)? else {
                    continue;
                };
                copy["assetId"] = id.into();
            }
            result.push(copy);
        }
        Ok(result)
    }
    fn design(&mut self, rows: &[&Value]) -> Result<Value> {
        let mut boards = Vec::new();
        let data = &self.source["data"];
        for s in rows {
            let id = self.id()?;
            let nodes = self.nodes(s)?;
            boards.push(json!({"id":id,"name":s["name"],"width":data["width"],"height":data["height"],"background":s["background"],"nodes":nodes}));
            if let Some(notes) = s["notes"].as_str().filter(|t| !t.is_empty()) {
                self.attributions.push(notes.into());
            }
        }
        if !self.attributions.is_empty() {
            self.loss("Speaker notes are retained in this conversion report and are omitted from poster artwork.");
        }
        Ok(json!({"artboards":boards,"activeArtboardId":boards[0]["id"]}))
    }
    fn motion(&mut self, rows: &[&Value]) -> Result<Value> {
        if rows.len() > 1 {
            self.loss("Only the first selected surface is copied into this motion scene.");
        }
        let s = rows[0];
        let nodes = self.nodes(s)?;
        let data = &self.source["data"];
        let (w, h) = (
            s.get("width").unwrap_or(&data["width"]),
            s.get("height").unwrap_or(&data["height"]),
        );
        let scene = json!({"id":self.id()?,"name":s["name"],"background":s["background"],"startTicks":0,"durationTicks":5000,"nodes":nodes,"tracks":[]});
        self.loss("Artwork starts with a static five second scene. Add keyframes in Motion to animate it.");
        Ok(
            json!({"width":w,"height":h,"timebase":1000,"durationTicks":5000,"fps":30,"loop":false,"scenes":[scene]}),
        )
    }
    fn video(&mut self, rows: &[&Value]) -> Result<Value> {
        let mut d = video::default_data();
        for k in ["width", "height"] {
            d[k] = json!(self.source["data"][k]
                .as_f64()
                .ok_or("Invalid slide size")?
                .round() as u64);
        }
        let mut board = Vec::new();
        let mut visual = Vec::new();
        let mut titles = Vec::new();
        let mut cues = Vec::new();
        let mut ctx = WorkContext {
            now: String::new(),
            ids: vec![],
            next_id: 0,
        };
        let duration = d["timebase"].as_u64().ok_or("Invalid video timebase")? * 5;
        for (i, s) in rows.iter().enumerate() {
            let nodes = s["nodes"].as_array().ok_or("Missing slide objects")?;
            let image = nodes
                .iter()
                .find(|n| n["hidden"] != true && n["type"] == "image" && n["assetId"].is_string());
            let asset = match image {
                Some(n) => self.media(string(n, "assetId")?)?,
                None => None,
            };
            let title = cut(string(s, "name")?, 1000)?;
            let notes = cut(string(s, "notes")?, 10000)?;
            let caption = cut(
                &nodes
                    .iter()
                    .filter(|n| n["hidden"] != true && n["type"] == "text")
                    .filter_map(|n| n["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                10000,
            )?;
            let start = duration * i as u64;
            let mut scene = json!({"id":self.id()?,"title":title,"duration":duration,"narration":notes,"caption":caption,"transition":"cut"});
            let mut clip = json!({"id":self.id()?,"start":start,"duration":duration});
            if let Some(id) = asset {
                scene["assetId"] = id.clone().into();
                clip["assetId"] = id.clone().into();
                clip["kind"] = if self
                    .assets
                    .iter()
                    .find(|a| a["id"] == id)
                    .and_then(|a| a["mediaType"].as_str())
                    .is_some_and(|m| m.starts_with("video/"))
                {
                    "video"
                } else {
                    "image"
                }
                .into();
            } else {
                clip["kind"] = "placeholder".into();
                clip["text"] = format!(
                    "Missing media: {}",
                    if title.is_empty() {
                        "Untitled scene"
                    } else {
                        &title
                    }
                )
                .into();
            }
            visual.push(
                video::call("createVideoClip", &[clip], &mut ctx)
                    .map_err(|_| "Invalid converted video clip")?,
            );
            if !title.is_empty() {
                titles.push(video::call("createVideoClip",&[json!({"id":self.id()?,"kind":"text","text":title,"start":start,"duration":duration})],&mut ctx).map_err(|_|"Invalid converted title")?);
            }
            if !caption.is_empty() {
                cues.push(captions::call("createCaption",&[json!({"id":self.id()?,"text":caption,"start":start,"end":start+duration})],&mut ctx).map_err(|_|"Invalid converted caption")?);
            }
            board.push(scene);
        }
        let mut tracks = Vec::new();
        for (kind, name, clips) in [
            ("video", "Storyboard video", visual),
            ("audio", "Narration (add recorded audio)", vec![]),
            ("text", "Scene titles", titles),
        ] {
            tracks.push(json!({"id":self.id()?,"name":name,"type":kind,"muted":false,"locked":false,"gain":1,"clips":clips}));
        }
        d["tracks"] = tracks.into();
        d["storyboard"] = board.into();
        d["captions"] = cues.into();
        self.loss("Slides become five second storyboard scenes with editable titles/captions and the first eligible image. Other artwork, charts, tables and slide layout are omitted.");
        self.loss("Slides without copied images have visible missing-media placeholders.");
        self.loss("Speaker notes remain narration script text; no speech or audio is generated.");
        Ok(d)
    }
}
pub fn convert(
    source: &Value,
    options: &Options,
    mut next: impl FnMut() -> Option<String>,
    at: &str,
) -> Result<Converted> {
    let source = validate_work_document(source).map_err(|_| "Invalid saved Work project")?;
    let kind = string(&source, "kind")?;
    if !Target::allowed(kind).contains(&options.target) {
        return Err("Unsupported conversion");
    }
    let all = source_rows(&source)?;
    let mut selected = all
        .iter()
        .filter(|s| {
            options.selected.is_empty()
                || s["id"]
                    .as_str()
                    .is_some_and(|id| options.selected.contains(id))
        })
        .collect::<Vec<_>>();
    if !options.selected.is_empty() && selected.len() != options.selected.len() {
        return Err("A selected source object changed");
    }
    let mut b = Build {
        source: &source,
        opt: options,
        next: &mut next,
        assets: vec![],
        seen: BTreeSet::new(),
        losses: vec![],
        attributions: vec![],
    };
    if kind == "slides" {
        let before = selected.len();
        selected.retain(|s| s["hidden"] != true);
        if selected.is_empty() {
            return Err("Show at least one selected slide before converting");
        }
        match before - selected.len() {
            0 => (),
            1 => b.loss("One hidden slide was omitted from the conversion."),
            n => b.loss(format!(
                "{n} hidden slides were omitted from the conversion."
            )),
        }
    }
    if selected.is_empty() && kind != "document" {
        return Err("Choose at least one saved source surface");
    }
    let data = match options.target {
        Target::Slides => slides::build(&mut b, &selected)?,
        Target::Design => b.design(&selected)?,
        Target::Motion => b.motion(&selected)?,
        Target::Video => b.video(&selected)?,
    };
    let title = format!("{} — {}", string(&source, "title")?, options.target.title());
    let doc = json!({"version":2,"id":b.id()?,"kind":options.target.kind(),"title":title,"revision":0,"createdAt":at,"updatedAt":at,"assets":b.assets,"data":data});
    let mut seen = BTreeSet::new();
    b.attributions.retain(|s| seen.insert(s.clone()));
    let report = json!({"sourceItemId":source["id"],"sourceRevision":source["revision"],"conversion":format!("{kind}-to-{}",options.target.kind()),"attributions":b.attributions,"losses":b.losses,"notes":[]});
    if report["attributions"]
        .as_array()
        .unwrap()
        .iter()
        .chain(report["losses"].as_array().unwrap())
        .any(|s| {
            s.as_str().is_none_or(|s| {
                s.encode_utf16().count() > 100000
                    || s.chars()
                        .any(|c| c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
            })
        })
        || report["attributions"].as_array().unwrap().len() > 1000
        || report["losses"].as_array().unwrap().len() > 1000
        || super::json::js_stringify(&report)
            .map_err(|_| "Invalid conversion report")?
            .len()
            > 1024 * 1024
    {
        return Err("Conversion report exceeds the original limit");
    }
    Ok(Converted {
        document: validate_work_document(&doc)
            .map_err(|_| "Converted document exceeds original limits")?,
        report,
    })
}
