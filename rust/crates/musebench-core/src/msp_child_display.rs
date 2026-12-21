//! Text-only presentation of a verified child session. Fields excluded here
//! remain unavailable to the viewer. They are never used for routing.
use super::VerifiedChildInspection;
use serde_json::Value;
#[path = "msp_child_public.rs"]
mod public;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildActivityRow {
    pub item_id: String,
    pub kind: String,
    pub status: Option<String>,
    pub tool: Option<String>,
    recorded_at_source: Option<String>,
    pub text: String,
    pub shortened: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildInspectionView {
    pub session_id: String,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub mode: String,
    pub available: bool,
    pub reason: Option<String>,
    pub items: Vec<ChildActivityRow>,
    pub total: usize,
    pub omitted: usize,
    pub shortened: bool,
    pub tokens: Option<[u64; 3]>,
    pub model_turn_running: Option<bool>,
    pub queued_inputs: Option<usize>,
    pub delivered_inputs: Option<usize>,
    pub pruned_subagents: Option<usize>,
}

fn clipped(s: &str, limit: usize, exact: &mut bool) -> (String, usize, bool) {
    let units: Vec<_> = s.encode_utf16().take(limit).collect();
    let used = units.len();
    if units.last().is_some_and(|u| (0xd800..=0xdbff).contains(u)) { *exact = false; }
    (
        String::from_utf16_lossy(&units),
        used,
        s.encode_utf16().nth(limit).is_some(),
    )
}
fn label(v: &Value, exact: &mut bool) -> Option<String> {
    Some(clipped(v.as_str()?, 200, exact).0)
}
impl VerifiedChildInspection {
    pub fn display(&self) -> ChildInspectionView {
        self.view(&mut true)
    }
    fn view(&self, exact: &mut bool) -> ChildInspectionView {
        let read = &self.original_read;
        let session = &read["session"];
        let h = &read["history"];
        let mode = label(&h["mode"], exact).unwrap_or_else(|| "unknown".into());
        let snap = &h["snapshot"];
        let state = (matches!(mode.as_str(), "snapshot" | "anchoredSnapshot")
            && snap["schemaVersion"] == 1
            && read["viewCursor"].is_string()
            && snap["viewCursor"] == read["viewCursor"])
            .then_some(&snap["state"]);
        let source = if mode == "inline" {
            h["items"].as_array()
        } else {
            state.and_then(|s| s["items"].as_array())
        };
        let total = source.map_or(0, Vec::len);
        let available = source.is_some();
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        let mut remaining = 65_536;
        for item in source.into_iter().flatten().rev().take(200) {
            if remaining == 0 {
                break;
            }
            let (Some(id), Some(kind)) = (item["itemId"].as_str(), item["kind"].as_str()) else {
                continue;
            };
            if id.is_empty() || id.encode_utf16().count() > 200 || !seen.insert(id) {
                continue;
            }
            let raw = match kind {
                "userMessage" | "agentMessage" => &item["text"],
                "toolCall" | "userShell" => &item["visibleOutput"],
                _ => &item["fallbackText"],
            };
            let (text, used, clipped_body) =
                clipped(raw.as_str().unwrap_or(""), remaining.min(8192), exact);
            remaining -= used;
            items.push(ChildActivityRow {
                item_id: id.into(),
                kind: clipped(kind, 200, exact).0,
                status: label(&item["status"], exact),
                tool: label(&item["tool"], exact),
                recorded_at_source: item["recordedAt"].as_str().map(str::to_owned),
                text,
                shortened: clipped_body || item["truncated"] == true || item["outputRef"] == true,
            });
        }
        items.reverse();
        let reason = if available {
            None
        } else if mode == "none" {
            Some(match label(&h["noneReason"], exact).filter(|s| !s.is_empty()) {
                Some(s) => format!("Muse did not return activity ({s})."),
                None => "Muse did not return activity.".into(),
            })
        } else {
            Some("This history format is unavailable in this viewer.".into())
        };
        let tokens = state.filter(|_| available).and_then(|s| {
            let n = |k: &str| {
                s["tokenUsage"][k].as_f64().filter(|n| n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(n)).map(|n|n as u64)
            };
            Some([n("promptTokens")?, n("outputTokens")?, n("totalTokens")?])
        });
        ChildInspectionView {
            model_turn_running: self.model_turn_running,
            queued_inputs: self.queued_inputs,
            delivered_inputs: self.delivered_inputs,
            pruned_subagents: self.pruned_subagents,
            session_id: session["sessionId"].as_str().unwrap_or_default().to_owned(),
            kind: label(&session["kind"], exact),
            status: label(&session["status"], exact),
            model: label(&session["modelId"], exact),
            provider: label(&session["providerId"], exact),
            mode,
            available,
            reason,
            total,
            omitted: total - items.len(),
            shortened: items.iter().any(|r| r.shortened),
            items,
            tokens,
        }
    }
}
