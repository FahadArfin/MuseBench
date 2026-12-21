//! Source templates and sample choices from the original Work gallery.
use super::{document::js_whitespace, error::utf16_prefix};
use crate::history_find::js_lowercase;
use serde::Deserialize;
use std::sync::LazyLock;

pub const TEAMS: [&str; 6] = [
    "finance",
    "operations",
    "marketing",
    "sales",
    "analytics",
    "engineering",
];
pub const KINDS: [&str; 4] = ["dashboard", "motion", "document", "slides"];
#[derive(Deserialize, Clone)]
pub struct Entry {
    pub id: String,
    pub team: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub brief: String,
    pub sample: bool,
}
static CATALOG: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("business_catalog.json")).expect("original Work catalog")
});
pub fn gallery(query: &str, team: Option<&str>, kind: Option<&str>) -> Vec<&'static Entry> {
    let folded = js_lowercase(query);
    let words = folded
        .split(js_whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    CATALOG
        .iter()
        .filter(|e| {
            if e.sample {
                return true;
            }
            if team.is_some_and(|t| e.team != t) || kind.is_some_and(|v| e.kind != v) {
                return false;
            }
            let text = js_lowercase(&format!(
                "{} {} {} {} {}",
                e.title, e.description, e.team, e.kind, e.brief
            ));
            words.iter().all(|term| text.contains(term))
        })
        .collect()
}
#[derive(Clone)]
pub enum Choice {
    Catalog {
        id: String,
        sample_team: Option<String>,
    },
    Custom {
        team: String,
        kind: String,
        brief: String,
    },
}
impl Choice {
    pub fn resolve(&self) -> Option<Entry> {
        match self {
            Self::Catalog { id, sample_team } => {
                let mut e = CATALOG.iter().find(|e| &e.id == id)?.clone();
                if let Some(team) = sample_team {
                    if !e.sample || !TEAMS.contains(&team.as_str()) {
                        return None;
                    }
                    e.team = team.clone();
                }
                Some(e)
            }
            Self::Custom { team, kind, brief } => {
                let brief = brief.trim_matches(js_whitespace);
                if brief.contains('\0')
                    || brief.is_empty()
                    || brief.encode_utf16().count() > 12000
                    || !TEAMS.contains(&team.as_str())
                    || !KINDS.contains(&kind.as_str())
                {
                    return None;
                }
                let first = brief.split('\n').next()?.trim_end_matches('\r');
                let title = utf16_prefix(first, 80)?
                    .trim_matches(js_whitespace)
                    .to_owned();
                Some(Entry {
                    id: "custom".into(),
                    team: team.clone(),
                    kind: kind.clone(),
                    title,
                    description: String::new(),
                    brief: brief.into(),
                    sample: false,
                })
            }
        }
    }
}
