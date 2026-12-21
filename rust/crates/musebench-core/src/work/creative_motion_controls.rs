use super::super::super::{WorkContext, motion};
pub const PROPERTIES: [&str; 6] = motion::PROPERTIES;
pub const EASINGS: [&str; 5] = motion::EASINGS;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub start: u32,
    pub duration: u32,
    pub can_add: bool,
}
#[derive(Clone, Debug)]
pub struct Node {
    pub scene: String,
    pub id: String,
    pub name: String,
    pub duration: u32,
    pub chart: Option<Chart>,
    pub text: Option<String>,
    properties: [f64; 4],
    tracks: std::sync::Arc<[Value]>,
}
impl Node {
    pub fn editor_value(&self, property: &str, tick: u32) -> Option<f64> {
        self.sampled_value(property, tick)
    }
    fn sampled_value(&self, property: &str, tick: u32) -> Option<f64> {
        let base = match property {
            "scaleX" | "scaleY" => 1.,
            _ => self.properties[["x", "y", "rotation", "opacity"].iter().position(|p| *p == property)?],
        };
        let Some(track) = self.tracks.iter().find(|t| t["property"] == property) else {
            return Some(base);
        };
        motion::interpolate(Some(track), Some(&json!(tick)), Some(&json!(base)))
            .ok()?
            .as_f64()
    }
}

#[cfg(test)]
#[test]
fn editor_value_samples_scale_keyframes_and_defaults_missing_axis() {
    let node = Node {
        scene: "scene".into(), id: "node".into(), name: "Node".into(),
        duration: 1000, chart: None, text: None, properties: [0., 0., 0., 1.],
        tracks: vec![json!({"property":"scaleX","keyframes":[
            {"tick":0,"value":2.,"easing":"linear"},
            {"tick":1000,"value":4.,"easing":"linear"}
        ]})].into(),
    };
    assert_eq!(node.editor_value("scaleX", 500), Some(3.));
    assert_eq!(node.editor_value("scaleY", 500), Some(1.));
    assert_eq!(node.editor_value("unknown", 500), None);
}
#[derive(Clone, Debug)]
pub struct Chart {
    pub labels: String,
    pub values: String,
    data: Value,
}
impl Chart {
    fn read(data: &Value) -> Option<Self> {
        let labels = data["labels"]
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?
            .join(",");
        let values = data["values"]
            .as_array()?
            .iter()
            .map(|n| super::super::super::json::js_stringify(n).ok())
            .collect::<Option<Vec<_>>>()?
            .join(",");
        Some(Self {
            labels,
            values,
            data: data.clone(),
        })
    }
    fn replacement(&self, labels: &str, values: &str) -> Option<Value> {
        // Treat untouched fields as untouched, as the original separate onChange
        // callbacks do. This preserves existing labels that themselves contain commas.
        if labels.len() > 4_004_000 || values.len() > 4_004_000 {
            return None;
        }
        let mut next = self.data.clone();
        if labels != self.labels {
            let parts = labels.split(',').take(1001).collect::<Vec<_>>();
            if parts.len() > 1000
                || parts.iter().any(|s| {
                    super::super::super::document::string(&json!(s), "chart label", 1000, false)
                        .is_err()
                })
            {
                return None;
            }
            next["labels"] = json!(parts);
        }
        if values != self.values {
            let parts = values
                .split(',')
                .take(1001)
                .map(|s| super::super::super::scene::js_number(&json!(s)).ok())
                .collect::<Option<Vec<_>>>()?;
            if parts.len() > 1000
                || parts
                    .iter()
                    .any(|v| !v.is_finite() || !(-1e100..=1e100).contains(v))
            {
                return None;
            }
            let same = next["values"].as_array()?.len() == parts.len()
                && next["values"]
                    .as_array()?
                    .iter()
                    .zip(&parts)
                    .all(|(a, b)| a.as_f64() == Some(*b));
            if !same {
                next["values"] = json!(parts);
            }
        }
        if next["labels"].as_array()?.len() != next["values"].as_array()?.len() {
            return None;
        }
        if crate::work::blocks::has_chart_series_metadata(&next) {
            crate::work::blocks::validate_chart(&next, "chart").ok()?;
        }
        (next != self.data).then_some(next)
    }
}
#[derive(Clone, Debug)]
pub struct Key {
    pub scene: String,
    pub node: String,
    pub track: String,
    pub id: String,
    pub property: String,
    pub tick: u32,
    pub duration: u32,
    pub value: f64,
    pub easing: String,
}
#[derive(Clone, Debug)]
pub enum Entry {
    Scene(Scene),
    Node(Node),
    Key(Key),
}
/// Locations refer to the exact reviewed ten-row inspector pages. The rail
/// can show a whole scene but edits still require the selected row's page.
#[derive(Default, Debug)]
pub struct Index {
    pub scenes: Vec<Scene>,
    pub layers: Vec<Layer>,
    pub keys: Vec<Key>,
    pages: BTreeMap<String, usize>,
}
#[derive(Debug)]
pub struct Layer {
    pub scene: String,
    pub id: String,
    pub name: String,
    base: [f64; 5],
    tracks: Arc<[Value]>,
}
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}
impl Layer {
    /// Use the same interpolation and unscaled top-left origin as sampleMotionScene.
    pub fn geometry(&self, tick: u32) -> Option<Geometry> {
        let [mut x, mut y, width, height, mut rotation] = self.base;
        let (mut sx, mut sy) = (1., 1.);
        for track in self.tracks.iter() {
            let value = match track["property"].as_str()? {
                "x" => &mut x,
                "y" => &mut y,
                "scaleX" => &mut sx,
                "scaleY" => &mut sy,
                "rotation" => &mut rotation,
                _ => continue,
            };
            *value = motion::interpolate(Some(track), Some(&json!(tick)), Some(&json!(*value))).ok()?.as_f64()?;
        }
        Some(Geometry { x, y, width: width * sx, height: height * sy, rotation, scale_x: sx, scale_y: sy })
    }
}
impl Index {
    pub fn page(&self, id: &str) -> Option<usize> {
        self.pages.get(id).copied()
    }
    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }
    pub fn key(&self, id: &str) -> Option<&Key> {
        self.keys.iter().find(|k| k.id == id)
    }
    pub fn collision(&self, key: &Key, tick: u32) -> bool {
        self.keys.iter().any(|k| {
            k.track == key.track && k.scene == key.scene && k.id != key.id && k.tick == tick
        })
    }
}
#[derive(Clone, Debug)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    pub fps: u32,
    pub looping: bool,
    pub rows: Vec<Entry>,
    pub more: bool,
    pub index: Arc<Index>,
}
impl Page {
    pub(super) fn from_data(d: &Value, index: usize) -> Option<Self> {
        let first = index.checked_mul(10)?;
        let mut offset = 0usize;
        let mut rows = Vec::new();
        let mut catalog = Index::default();
        let mut visible = |id: &str| {
            let next = offset;
            catalog.pages.insert(id.to_owned(), next / 10);
            offset = offset.saturating_add(1);
            next >= first && next - first < 10
        };
        let total_nodes = d["scenes"]
            .as_array()?
            .iter()
            .map(|s| s["nodes"].as_array().map(Vec::len))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .sum::<usize>();
        for s in d["scenes"].as_array()? {
            let scene = s["id"].as_str()?;
            let duration = u32::try_from(s["durationTicks"].as_u64()?).ok()?;
            let summary = Scene {
                    id: scene.into(),
                    name: s["name"].as_str()?.into(),
                    start: u32::try_from(s["startTicks"].as_u64()?).ok()?,
                    duration,
                    can_add: s["nodes"].as_array()?.len()
                        < super::super::super::limits::MAX_NODES_PER_SURFACE
                        && total_nodes < super::super::super::limits::MAX_NODES,
                };
            if visible(scene) {
                rows.push(Entry::Scene(summary.clone()));
            }
            catalog.scenes.push(summary);
            let nodes = s["nodes"].as_array()?;
            let mut by_layer = BTreeMap::<&str, Vec<Value>>::new();
            for track in s["tracks"].as_array()? {
                by_layer.entry(track["nodeId"].as_str()?).or_default().push(track.clone());
            }
            let active = nodes
                .iter()
                .filter(|n| n["locked"] != true && n["hidden"] != true)
                .filter_map(|n| n["id"].as_str())
                .collect::<std::collections::BTreeSet<_>>();
            for node in nodes {
                let id = node["id"].as_str()?;
                if !active.contains(id) {
                    continue;
                }
                let kind = node["type"].as_str()?;
                let text = node["text"].as_str().unwrap_or("").chars().take(32).collect::<String>();
                let name = if text.is_empty() { kind.to_owned() } else { format!("{kind} · {text}") };
                let tracks: Arc<[Value]> = by_layer.remove(id).unwrap_or_default().into();
                catalog.layers.push(Layer {
                    scene: scene.into(), id: id.into(), name: name.clone(),
                    base: ["x", "y", "width", "height", "rotation"].map(|p| node[p].as_f64().unwrap_or(0.)),
                    tracks: tracks.clone(),
                });
                if visible(id) {
                    rows.push(Entry::Node(Node {
                        properties: ["x", "y", "rotation", "opacity"]
                            .map(|p| node[p].as_f64().unwrap_or(0.)),
                        tracks,
                        scene: scene.into(),
                        id: id.into(),
                        name,
                        text: if kind == "text" { Some(node["text"].as_str()?.into()) } else { None },
                        duration,
                        chart: if kind == "chart" {
                            Some(Chart::read(&node["chart"])?)
                        } else {
                            None
                        },
                    }));
                }
            }
            for t in s["tracks"].as_array()? {
                let node = t["nodeId"].as_str()?;
                if !active.contains(node) {
                    continue;
                }
                for k in t["keyframes"].as_array()? {
                    let key = Key {
                            scene: scene.into(),
                            node: node.into(),
                            track: t["id"].as_str()?.into(),
                            id: k["id"].as_str()?.into(),
                            property: t["property"].as_str()?.into(),
                            tick: u32::try_from(k["tick"].as_u64()?).ok()?,
                            value: k["value"].as_f64()?,
                            duration,
                            easing: k["easing"].as_str()?.into(),
                        };
                    if visible(&key.id) {
                        rows.push(Entry::Key(key.clone()));
                    }
                    catalog.keys.push(key);
                }
            }
        }
        Some(Self {
            width: d["width"].as_f64()?,
            height: d["height"].as_f64()?,
            fps: u32::try_from(d["fps"].as_u64()?).ok()?,
            looping: d["loop"].as_bool()?,
            rows,
            more: offset > first.saturating_add(10),
            index: Arc::new(catalog),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Pose {
    Position(f64, f64),
    Scale(f64, f64),
    Rotation(f64),
}
impl Pose {
    fn values(self) -> Vec<(&'static str, f64)> {
        match self {
            Self::Position(x, y) => vec![("x", x), ("y", y)],
            Self::Scale(x, y) => vec![("scaleX", x), ("scaleY", y)],
            Self::Rotation(angle) => vec![("rotation", angle)],
        }
    }
}
#[derive(Debug)]
pub enum Change {
    Text {
        scene: String,
        node: String,
        text: String,
    },
    Transform {
        scene: String,
        node: String,
        tick: u32,
        pose: Pose,
        easing: String,
    },
    Add {
        scene: String,
        chart: bool,
    },
    Chart {
        scene: String,
        node: String,
        labels: String,
        values: String,
    },
    Rate(u32),
    Loop(bool),
    Duration {
        scene: String,
        ticks: u32,
    },
    Set {
        scene: String,
        node: String,
        property: String,
        tick: u32,
        value: f64,
        easing: String,
    },
    Preset {
        scene: String,
        node: String,
        preset: String,
    },
    Update {
        scene: String,
        track: String,
        key: String,
        value: f64,
        easing: String,
    },
    Move {
        scene: String,
        track: String,
        key: String,
        tick: u32,
    },
    Delete {
        scene: String,
        track: String,
        key: String,
    },
}
fn valid_value(property: &str, value: f64) -> bool {
    value.is_finite()
        && match property {
            "opacity" => (0.0..=1.0).contains(&value),
            "scaleX" | "scaleY" => (0.001..=100.0).contains(&value),
            "x" | "y" | "rotation" => (-100000.0..=100000.0).contains(&value),
            _ => false,
        }
}
impl Change {
    pub(super) fn ids(&self) -> usize {
        match self {
            Self::Add { .. } => 1,
            Self::Set { .. } => 2,
            Self::Transform { .. } => 4,
            Self::Preset { .. } => 9,
            _ => 0,
        }
    }
    pub fn permitted(&self, page: &Page) -> bool {
        let node = |scene: &str, id: &str| {
            page.rows.iter().find_map(|r| match r {
                Entry::Node(n) if n.scene == scene && n.id == id => Some(n),
                _ => None,
            })
        };
        let key = |scene: &str, track: &str, id: &str| {
            page.rows.iter().find_map(|r| match r {
                Entry::Key(k) if k.scene == scene && k.track == track && k.id == id => Some(k),
                _ => None,
            })
        };
        match self{
            Self::Text { scene, node: id, text } => node(scene, id)
                .and_then(|n| n.text.as_ref())
                .is_some_and(|old| old != text
                    && super::super::super::document::string(&json!(text), "motion text", super::super::super::limits::MAX_TEXT_LENGTH, false).is_ok()),
            Self::Transform { scene, node: id, tick, pose, easing } => node(scene, id)
                .is_some_and(|n| {
                    let values = pose.values();
                    *tick <= n.duration && motion::EASINGS.contains(&easing.as_str())
                        && values.iter().all(|(p, v)| valid_value(p, *v))
                        && values.iter().any(|(p, v)| n.sampled_value(p, *tick).is_some_and(|old| old != *v))
                }),
            Self::Add{scene,..}=>page.rows.iter().any(|r|matches!(r,Entry::Scene(s) if s.id==*scene&&s.can_add)),
            Self::Chart{scene,node:id,labels,values}=>node(scene,id).and_then(|n|n.chart.as_ref()).and_then(|c|c.replacement(labels,values)).is_some(),
            Self::Rate(fps)=>(1..=60).contains(fps)&&page.fps!=*fps,Self::Loop(v)=>page.looping!=*v,
            Self::Duration{scene,ticks}=>page.rows.iter().any(|r|matches!(r,Entry::Scene(s) if s.id==*scene&&s.duration!=*ticks&&(1..=120000).contains(ticks))),
            Self::Set{scene,node:id,property,tick,value,easing}=>node(scene,id).is_some_and(|n|*tick<=n.duration)&&motion::PROPERTIES.contains(&property.as_str())&&motion::EASINGS.contains(&easing.as_str())&&match property.as_str(){"opacity"=>(0. ..=1.).contains(value),"scaleX"|"scaleY"=>(0.001..=100.).contains(value),_=>(-100000. ..=100000.).contains(value)},
            Self::Preset{scene,node:id,preset}=>node(scene,id).is_some()&&matches!(preset.as_str(),"fade"|"slide"|"scale"),
            Self::Update{scene,track,key:id,value,easing}=>key(scene,track,id).is_some_and(|k|
                (k.value!=*value || k.easing!=*easing) && valid_value(&k.property,*value)
                && motion::EASINGS.contains(&easing.as_str())),
            Self::Move{scene,track,key:id,tick}=>key(scene,track,id).is_some_and(|k|k.tick!=*tick&&*tick<=k.duration&&!page.index.collision(k,*tick)),
            Self::Delete{scene,track,key:id}=>key(scene,track,id).is_some(),
        }
    }
    pub(super) fn apply(&self, data: &mut Value, ctx: &mut WorkContext) -> Option<()> {
        let op = match self {
            Self::Text { scene, node, text } => {
                let s = data["scenes"].as_array()?.iter().find(|s| s["id"] == *scene)?;
                let mut nodes = s["nodes"].as_array()?.clone();
                let layer = nodes.iter_mut().find(|n| n["id"] == *node)?;
                if layer["type"] != "text" || layer["locked"] == true || layer["hidden"] == true || layer["text"] == *text {
                    return None;
                }
                layer["text"] = json!(text);
                json!({"type":"replaceNodes","sceneId":scene,"nodes":nodes})
            }
            Self::Transform { scene, node, tick, pose, easing } => {
                // The original editor keys only the axes that changed at the
                // playhead. Both updates are committed as one undoable edit.
                let s = data["scenes"].as_array()?.iter().find(|s| s["id"] == *scene)?;
                let layer = s["nodes"].as_array()?.iter().find(|n| n["id"] == *node)?;
                if layer["locked"] == true || layer["hidden"] == true || !motion::EASINGS.contains(&easing.as_str()) {
                    return None;
                }
                let tracks = s["tracks"].as_array()?;
                let mut assignments = Vec::new();
                for (property, value) in pose.values() {
                    if !valid_value(property, value) { return None; }
                    let base = if property.starts_with("scale") { json!(1) } else { layer[property].clone() };
                    let old = if let Some(t) = tracks.iter().find(|t| t["nodeId"] == *node && t["property"] == property) {
                        motion::interpolate(Some(t), Some(&json!(tick)), Some(&base)).ok()?.as_f64()?
                    } else {
                        base.as_f64()?
                    };
                    if old != value {
                        assignments.push(json!({"type":"setKeyframe","sceneId":scene,"nodeId":node,
                            "property":property,"tick":tick,"value":value,"easing":easing}));
                    }
                }
                let last = assignments.pop()?;
                let mut updated = data.clone();
                for assignment in assignments {
                    updated = motion::apply(Some(&updated), Some(&assignment), ctx).ok()?;
                }
                let next = motion::apply(Some(&updated), Some(&last), ctx).ok()?;
                *data = serde_json::from_str(&super::super::super::json::js_stringify(&next).ok()?).ok()?;
                return Some(());
            }
            Self::Add { scene, chart } => {
                let s = data["scenes"]
                    .as_array()?
                    .iter()
                    .find(|s| s["id"] == *scene)?;
                let mut nodes = s["nodes"].as_array()?.clone();
                if nodes.len() >= super::super::super::limits::MAX_NODES_PER_SURFACE {
                    return None;
                }
                let mut n = json!({"id":ctx.take_id().ok()?,"type":if *chart{"chart"}else{"shape"},"x":80,"y":80,"width":320,"height":160,"rotation":0,"opacity":1,"locked":false,"hidden":false,"style":{"fill":"#5c79e5"}});
                if *chart {
                    n["chart"] = json!({"type":"bar","labels":["A","B","C"],"values":[20,45,30]});
                } else {
                    n["shape"] = "rect".into();
                }
                nodes.push(n);
                json!({"type":"replaceNodes","sceneId":scene,"nodes":nodes})
            }
            Self::Chart {
                scene,
                node,
                labels,
                values,
            } => {
                let s = data["scenes"]
                    .as_array()?
                    .iter()
                    .find(|s| s["id"] == *scene)?;
                let mut nodes = s["nodes"].as_array()?.clone();
                let n = nodes.iter_mut().find(|n| n["id"] == *node)?;
                if n["type"] != "chart" || n["locked"] == true || n["hidden"] == true {
                    return None;
                }
                n["chart"] = Chart::read(&n["chart"])?.replacement(labels, values)?;
                json!({"type":"replaceNodes","sceneId":scene,"nodes":nodes})
            }
            Self::Rate(fps) => json!({"type":"settings","fps":fps}),
            Self::Loop(v) => json!({"type":"settings","loop":v}),
            Self::Duration { scene, ticks } => {
                json!({"type":"sceneDuration","sceneId":scene,"durationTicks":ticks})
            }
            Self::Set {
                scene,
                node,
                property,
                tick,
                value,
                easing,
            } => {
                json!({"type":"setKeyframe","sceneId":scene,"nodeId":node,"property":property,"tick":tick,"value":value,"easing":easing})
            }
            Self::Preset {
                scene,
                node,
                preset,
            } => json!({"type":"preset","sceneId":scene,"nodeId":node,"preset":preset}),
            Self::Update {
                scene,
                track,
                key,
                value,
                easing,
            } => {
                // Resolve the retained key identity, rather than accepting an editable
                // node/property/tick tuple that could accidentally create another key.
                let s = data["scenes"]
                    .as_array()?
                    .iter()
                    .find(|s| s["id"] == *scene)?;
                let t = s["tracks"].as_array()?.iter().find(|t| t["id"] == *track)?;
                let k = t["keyframes"]
                    .as_array()?
                    .iter()
                    .find(|k| k["id"] == *key)?;
                let n = s["nodes"]
                    .as_array()?
                    .iter()
                    .find(|n| n["id"] == t["nodeId"])?;
                if n["locked"] == true
                    || n["hidden"] == true
                    || !valid_value(t["property"].as_str()?, *value)
                    || !motion::EASINGS.contains(&easing.as_str())
                {
                    return None;
                }
                json!({"type":"setKeyframe","sceneId":scene,"nodeId":t["nodeId"],"property":t["property"],"tick":k["tick"],"value":value,"easing":easing})
            }
            Self::Move {
                scene,
                track,
                key,
                tick,
            } => {
                json!({"type":"moveKeyframe","sceneId":scene,"trackId":track,"keyframeId":key,"tick":tick})
            }
            Self::Delete { scene, track, key } => {
                json!({"type":"deleteKeyframe","sceneId":scene,"trackId":track,"keyframeId":key})
            }
        };
        let next = motion::apply(Some(data), Some(&op), ctx).ok()?;
        // Original JavaScript serializes integral interpolated numbers as integers in saved JSON.
        *data = serde_json::from_str(&super::super::super::json::js_stringify(&next).ok()?).ok()?;
        Some(())
    }
}
