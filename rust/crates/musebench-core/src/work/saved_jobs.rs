//! Project historical Work jobs without carrying destinations, raw errors,
//! renderer settings or frozen document contents into the UI.
use super::{date, revision, uuid};
use serde_json::Value;
#[path = "saved_job_export.rs"]
mod historical;
pub use historical::HistoricalExport;

pub struct SavedJob {
    export_record: bool,
    source_kind: Option<&'static str>,
    pub catalog: [u8; 32],
    pub render_session: bool,
    pub has_stage: bool,
    pub id: String,
    pub item: String,
    pub title: String,
    pub revision: Option<u64>,
    pub source_matches: bool,
    pub format: String,
    pub state: String,
    pub when: Option<String>,
    pub remote: bool,
    pub uncertain: bool,
    pub persistence_error: bool,
    pub reason: Option<&'static str>,
    pub recorded_hash: Option<String>,
    pub recorded_bytes: Option<u64>,
    pub receipt_summary: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JobCheck {
    PrivateStage,
    ManagedArtifact,
}

pub struct JobObservation {
    pub copy_format: Option<crate::work::document_print::source::Format>,
    pub message: String,
    pub preview_png: Option<Vec<u8>>,
}

impl SavedJob {
    /// Reopen the verified source with fresh options. A saved record never
    /// authorizes replaying a request or reusing its output destination.
    pub fn can_prepare_export(&self) -> bool {
        self.export_record && !self.render_session && self.source_matches && !self.has_stage
            && !self.remote && !self.uncertain && !self.persistence_error
            && matches!(self.state.as_str(), "failed" | "cancelled" | "interrupted")
    }

    pub fn needs_review(&self) -> bool {
        self.uncertain || self.state != "completed"
    }

    pub fn project(filename: &str, bytes: &[u8]) -> Option<Self> {
        let row: Value = serde_json::from_slice(bytes).ok()?;
        Self::from_record(filename, &row)
    }

    fn from_record(filename: &str, row: &Value) -> Option<Self> {
        let id = row["id"].as_str()?;
        if !uuid(id) || filename.strip_suffix(".json") != Some(id) {
            return None;
        }
        let item = row["itemId"].as_str()?;
        if item.is_empty() || item.len() > 128
            || !item.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let state = row["state"].as_str()?;
        let format = row["format"].as_str()?;
        let unfinished = matches!(state, "queued" | "running" | "cancelling");
        if !(unfinished || matches!(state, "completed" | "failed" | "cancelled" | "interrupted"))
            || !matches!(format, "png" | "jpg" | "jpeg" | "webp" | "svg" | "pdf" | "pptx" | "docx"
                | "mp4" | "gif" | "srt" | "vtt" | "html" | "json" | "md" | "csv" | "zip")
        {
            return None;
        }
        let flag = |key: &str| match row.get(key) {
            None => Some(false),
            Some(value) => value.as_bool(),
        };
        let persistence_error = row.get("persistenceError").is_some();
        let uncertain = flag("uncertainOutcome")? || unfinished || persistence_error
            || row["error"] == "Retained render outcome unknown; private output requires recovery.";
        let doc = &row["document"];
        let rev = revision(&row["revision"]);
        let source_matches = rev.is_some() && doc["id"] == item && revision(&doc["revision"]) == rev;
        let title = doc["title"].as_str().map(str::trim)
            .filter(|s| source_matches && !s.is_empty() && !s.contains(['/', '\\', ':'])
                && !s.chars().any(char::is_control))
            .unwrap_or("Saved Work job").chars().take(120).collect();
        let reason = row.get("error").map(|error| match error.as_str() {
            Some("Cancelled by user") => "Cancelled by the user.",
            Some("App shutdown interrupted this job") => "Interrupted during shutdown.",
            Some("The app stopped before this job started.") => "The app stopped before the job started.",
            Some("The app stopped before this job completed. Review it before retrying.") =>
                "The app stopped before the job completed.",
            Some("Retained render outcome unknown; private output requires recovery.") =>
                "The render outcome is unknown. Check for private output before exporting again.",
            Some("Retained Work runtime qualification is pending or unavailable." | "Retained renderer unavailable.") =>
                "The renderer was unavailable.",
            Some("Source job snapshot changed." | "Saved render revision changed.") =>
                "The source revision changed.",
            _ => "Another error was recorded.",
        });
        let receipt = &row["receipt"];
        let matches_receipt = state=="completed" && source_matches && receipt["itemId"]==item
            && receipt["format"]==format && revision(&receipt["revision"])==rev;
        let receipt_summary=matches_receipt.then(||{
            // Only project typed receipt facts. Raw runner warnings can contain paths or credentials.
            let mut lines=vec![format!("Item {item}")];
            if let Some(at)=date(&receipt["completedAt"]){lines.push(format!("Completed {at}"));}
            if let Some(bytes)=receipt["bytes"].as_u64().filter(|b|*b<=9_007_199_254_740_991){
                lines.push(format!("{bytes} bytes recorded"));
            }
            if let Some(assets)=receipt["sourceAssetHashes"].as_array().filter(|a|a.len()<=4096){
                let valid=assets.iter().all(|hash|hash.as_str().is_some_and(|s|
                    s.len()==64 && s.bytes().all(|b|b.is_ascii_hexdigit())));
                if valid {lines.push(format!("{} source asset hashes",assets.len()));}
            }
            if let Some(fonts)=receipt["renderedFonts"].as_array().filter(|f|f.len()<=4096){
                lines.push(format!("{} rendered fonts",fonts.len()));
            }
            if let Some(editable)=receipt["editable"].as_bool(){
                lines.push(if editable{"Editable output"}else{"Flattened output"}.to_owned());
            }
            if let Some(verified)=receipt["independentOfficeVerified"].as_bool(){
                lines.push(if verified{"Office verification recorded"}else{"Office verification unconfirmed"}.to_owned());
            }
            if let Some(warnings)=receipt["warnings"].as_array().filter(|w|!w.is_empty() && w.len()<=100){
                lines.push(format!("{} export warning(s) recorded",warnings.len()));
            }
            lines.join(" · ")
        });
        let recorded_bytes = receipt["bytes"].as_u64().filter(|n| (1..=9_007_199_254_740_991).contains(n));
        let recorded_hash = receipt["hash"].as_str().filter(|hash| {
            state == "completed" && rev.is_some() && receipt["itemId"] == item && receipt["format"] == format
                && revision(&receipt["revision"]) == rev && hash.len() == 64
                && hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        }).map(str::to_owned);
        Some(Self {
            export_record: row["kind"] == "export" && row["receipt"].is_null(),
            source_kind: ["document", "slides", "design", "image", "motion", "video"]
                .into_iter()
                .find(|kind| doc["kind"] == *kind),
            catalog: [0; 32],
            render_session: false,
            has_stage: row.get("privateStage").is_some(),
            id: id.into(),
            item: item.into(),
            title,
            revision: rev,
            source_matches,
            format: format.to_ascii_uppercase(),
            state: state.into(),
            when: date(&row["updatedAt"]).or_else(|| date(&row["createdAt"])).map(str::to_owned),
            remote: flag("remote")?,
            uncertain,
            persistence_error,
            reason,
            recorded_hash,
            recorded_bytes,
            receipt_summary,
        })
    }
}
