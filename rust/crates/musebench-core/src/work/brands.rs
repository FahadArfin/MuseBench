//! Read-only projection of the persisted Studio Brand Kits catalog.
use super::{document::js_whitespace, validate_work_document};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrandStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BrandKit {
    pub id: String,
    pub name: String,
    pub colors: Vec<String>,
    pub fonts: Vec<String>,
    pub text_styles: BTreeMap<String, BrandStyle>,
}
#[derive(Clone)]
pub struct BrandPage {
    pub revision: String,
    pub items: Vec<BrandKit>,
    pub next_cursor: Option<String>,
}

fn array<'a>(kit: &'a Value, key: &str, limit: usize) -> Option<&'a [Value]> {
    match kit.get(key) {
        None => Some(&[]),
        Some(v) => v.as_array().filter(|a| a.len() <= limit).map(Vec::as_slice),
    }
}
fn bounded(s: &str, n: usize) -> bool {
    s.encode_utf16().count() <= n
}
fn color(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|s| matches!(s.len(), 3 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn font(s: &str) -> bool {
    static FONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[\p{L}\p{N} _.,-]+\z").unwrap());
    bounded(s, 100) && !s.trim_matches(js_whitespace).is_empty() && FONT.is_match(s)
}
fn text_styles(value: Option<&Value>) -> Option<BTreeMap<String, BrandStyle>> {
    let mut styles = BTreeMap::new();
    let Some(value) = value else {
        return Some(styles);
    };
    // Object.entries on an empty array or a boxed non-string primitive has no rows.
    if matches!(value, Value::Bool(_) | Value::Number(_))
        || value.as_array().is_some_and(Vec::is_empty)
        || value.as_str() == Some("")
    {
        return Some(styles);
    }
    for (key, style) in value.as_object()? {
        if !matches!(key.as_str(), "heading" | "body" | "caption") {
            return None;
        }
        let empty = json!({});
        let style = if style.as_array().is_some_and(Vec::is_empty) {
            &empty
        } else {
            style
        };
        let fields = style.as_object()?;
        let mut parsed = BrandStyle {
            font_family: None,
            color: None,
            font_size: None,
            font_weight: None,
        };
        for (name, value) in fields {
            match name.as_str() {
                "fontFamily" => {
                    parsed.font_family = Some(value.as_str().filter(|s| font(s))?.into())
                }
                "color" => parsed.color = Some(value.as_str().filter(|s| color(s))?.into()),
                "fontSize" => {
                    parsed.font_size = Some(value.as_f64().filter(|v| (1.0..=1000.0).contains(v))?)
                }
                "fontWeight" => {
                    parsed.font_weight =
                        Some(value.as_f64().filter(|v| (100.0..=900.0).contains(v))?)
                }
                _ => return None,
            }
        }
        styles.insert(key.clone(), parsed);
    }
    Some(styles)
}
pub(super) fn project(kit: &Value) -> Option<BrandKit> {
    let id = kit["id"]
        .as_str()
        .filter(|s| !s.is_empty() && bounded(s, 100))?;
    let name = kit["name"]
        .as_str()
        .filter(|s| bounded(s, 200))?
        .trim_matches(js_whitespace);
    if name.is_empty() {
        return None;
    }
    let colors = array(kit, "colors", 24)?
        .iter()
        .map(|v| v.as_str().filter(|s| color(s)).map(str::to_owned))
        .collect::<Option<_>>()?;
    let fonts = array(kit, "fonts", 12)?
        .iter()
        .map(|v| v.as_str().filter(|s| font(s)).map(str::to_owned))
        .collect::<Option<_>>()?;
    for logo in array(kit, "logos", 12)? {
        logo.as_str().filter(|s| !s.is_empty() && bounded(s, 100))?;
    }
    if let Some(assets) = kit.get("logoAssets") {
        assets.as_array().filter(|v| v.len() <= 12)?;
        validate_work_document(&json!({"version":2,"id":"brand-assets","kind":"image","title":"Brand assets","revision":0,
            "createdAt":"2026-01-01T00:00:00.000Z","updatedAt":"2026-01-01T00:00:00.000Z","assets":assets,
            "data":{"artboards":[{"id":"brand-board","name":"Assets","width":1,"height":1,"background":"#ffffff","nodes":[]}]}})).ok()?;
    }
    if let Some(namespace) = kit.get("logoStorageId") {
        namespace.as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })?;
    }
    Some(BrandKit {
        id: id.into(),
        name: name.into(),
        colors,
        fonts,
        text_styles: text_styles(kit.get("textStyles"))?,
    })
}
pub struct BrandSnapshot {
    revision: String,
    kits: Vec<BrandKit>,
}
impl BrandSnapshot {
    pub fn from_saved(bytes: Option<&[u8]>) -> Option<Self> {
        let revision = format!("{:x}", Sha256::digest(bytes.unwrap_or(b"absent")));
        let Some(bytes) = bytes else {
            return Some(Self {
                revision,
                kits: vec![],
            });
        };
        if bytes.len() > 2 * 1024 * 1024 {
            return None;
        }
        let saved: Value = serde_json::from_str(&String::from_utf8_lossy(bytes)).ok()?;
        if saved["version"].as_f64() != Some(1.) {
            return None;
        }
        let rows = saved["kits"].as_array().filter(|rows| rows.len() <= 500)?;
        let mut kits = Vec::with_capacity(rows.len());
        let mut ids = HashSet::new();
        for row in rows {
            let kit = project(row)?;
            if !ids.insert(kit.id.clone()) {
                return None;
            }
            kits.push(kit);
        }
        Some(Self { revision, kits })
    }
}

/// A cursor is spent at admission. Detail requests only resolve previously
/// displayed kits within the same snapshot and original actor generation.
#[derive(Default)]
pub struct BrandBrowse {
    revision: Option<String>,
    shown: usize,
    cursor: Option<String>,
}
pub enum BrandRead {
    First,
    Next { revision: String, offset: usize },
    Detail { revision: String, id: String },
}
impl BrandBrowse {
    pub fn admit(&mut self, params: &Value) -> Option<BrandRead> {
        let fields = params.as_object()?;
        if params["operation"] != "brands" {
            return None;
        }
        if let Some(id) = fields.get("id") {
            let id = id.as_str()?;
            let revision = params["revision"].as_str()?;
            if fields.len() != 3 || self.revision.as_deref() != Some(revision) {
                return None;
            }
            return Some(BrandRead::Detail {
                revision: revision.into(),
                id: id.into(),
            });
        }
        if fields
            .keys()
            .any(|k| !matches!(k.as_str(), "operation" | "cursor" | "revision"))
        {
            return None;
        }
        let cursor = match fields.get("cursor") {
            None => "",
            Some(value) => value.as_str()?,
        };
        if cursor.is_empty() {
            *self = Self::default();
            return Some(BrandRead::First);
        }
        let revision = params["revision"].as_str()?;
        if self.revision.as_deref() != Some(revision) || self.cursor.as_deref() != Some(cursor) {
            return None;
        }
        self.cursor = None;
        Some(BrandRead::Next {
            revision: revision.into(),
            offset: self.shown,
        })
    }
    pub fn page(
        &mut self,
        read: BrandRead,
        snapshot: BrandSnapshot,
        new_cursor: impl FnOnce() -> Option<String>,
    ) -> Option<BrandPage> {
        let BrandSnapshot { kits, revision } = snapshot;
        let offset = match read {
            BrandRead::First => 0,
            BrandRead::Next {
                revision: expected,
                offset,
            } if expected == revision => offset,
            BrandRead::Detail {
                revision: expected,
                id,
            } if expected == revision => {
                let item = kits
                    .into_iter()
                    .take(self.shown)
                    .find(|v| v.id == id && !v.id.contains('\0'))?;
                return Some(BrandPage {
                    revision,
                    items: vec![item],
                    next_cursor: None,
                });
            }
            _ => return None,
        };
        let end = (offset + 20).min(kits.len());
        let items = kits.get(offset..end)?.to_vec();
        if items.iter().any(|row| row.id.contains('\0')) {
            return None;
        }
        let next_cursor = if end < kits.len() {
            Some(new_cursor()?)
        } else {
            None
        };
        self.shown = end;
        self.revision = Some(revision.clone());
        self.cursor = next_cursor.clone();
        Some(BrandPage {
            revision,
            items,
            next_cursor,
        })
    }
}
