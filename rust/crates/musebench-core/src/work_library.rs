//! Native Work presentation state. No filesystem, store, document conversion or provider authority.
use crate::{protocol::Revision, work_protocol::*};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_ROWS: usize = 1000;
static NEXT_LIBRARY_VIEW: AtomicU64 = AtomicU64::new(1);
const MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkNavigation {
    OpenEditor(String),
    OpenAssets(String),
    OpenJobs(Option<String>),
    OpenFinance,
    OpenSites,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub document_version: Option<u64>,
    #[serde(default)]
    pub document_revision: Option<u64>,
}
impl LibraryItem {
    pub fn legacy(&self) -> bool {
        self.document_version != Some(2)
            || ![
                "design",
                "image",
                "slides",
                "document",
                "video",
                "motion",
                "dashboard",
            ]
            .contains(&self.kind.as_str())
    }
}
#[derive(Clone, Debug, Deserialize)]
pub struct TemplateSummary {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub favorite: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryTicket {
    pub generation: String,
    pub scope: u64,
    pub page: u64,
    pub revision: Option<Revision>,
}
#[derive(Clone, Debug)]
pub struct ImportReview {
    pub name: String,
    pub format: String,
    pub limitations: Vec<String>,
    pub warnings: Vec<String>,
    pub counts: [u64; 3],
    pub unsupported: bool,
    pub reference_available: bool,
    /// Complete source report, including original asset identity and per-surface loss codes.
    /// This is descriptive metadata; it grants no filesystem access.
    pub source_report: Value,
    token: String,
    kind: WorkKind,
    scope: u64,
    generation: String,
}
impl ImportReview {
    pub fn supports_reference(&self) -> bool {
        !self.unsupported && self.reference_available && matches!(self.kind, WorkKind::Slides)
    }
}
/// An opaque W4 grant, never a path or URL. Resolving bytes remains a host/W4 operation.
#[derive(Clone, Debug)]
pub struct ManagedThumbnail {
    pub generation: String,
    pub item_id: String,
    pub revision: u64,
    pub grant: String,
}
impl ManagedThumbnail {
    pub fn new(
        generation: &str,
        item: &str,
        revision: u64,
        grant: &str,
    ) -> Result<Self, &'static str> {
        if !safe_id(grant) || !safe_id(item) || !safe_id(generation) {
            return Err("Invalid managed thumbnail scope");
        }
        Ok(Self {
            generation: generation.into(),
            item_id: item.into(),
            revision,
            grant: grant.into(),
        })
    }
    pub fn matches(&self, generation: &str, item: &str, revision: u64) -> bool {
        self.generation == generation && self.item_id == item && self.revision == revision
    }
}
fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}
fn bounded_text(s: &str, max: usize) -> bool {
    s.len() <= max && !s.contains('\0')
}

pub struct WorkLibraryModel {
    library_view: String,
    pub generation: String,
    pub query: String,
    pub kind: Option<WorkKind>,
    pub sort: WorkSort,
    pub items: Vec<LibraryItem>,
    pub selected: Option<String>,
    pub cursor: Option<String>,
    pub revision: Option<Revision>,
    pub loading: bool,
    pub error: Option<String>,
    pub templates: Vec<TemplateSummary>,
    pub review: Option<ImportReview>,
    scope: u64,
    page: u64,
    pending: Option<LibraryTicket>,
    retained_bytes: usize,
}
impl WorkLibraryModel {
    pub fn new(generation: &str) -> Self {
        Self {
            library_view: format!("library-{}", NEXT_LIBRARY_VIEW.fetch_add(1, Ordering::Relaxed)),
            generation: generation.into(),
            query: String::new(),
            kind: None,
            sort: WorkSort::Updated,
            items: vec![],
            selected: None,
            cursor: None,
            revision: None,
            loading: false,
            error: None,
            templates: vec![],
            review: None,
            scope: 0,
            page: 0,
            pending: None,
            retained_bytes: 0,
        }
    }
    pub fn reset_generation(&mut self, generation: &str) {
        *self = Self::new(generation);
    }
    pub fn refresh(
        &mut self,
        query: &str,
        kind: Option<WorkKind>,
        sort: WorkSort,
    ) -> LibraryTicket {
        self.scope += 1;
        self.page = 0;
        self.query = query.chars().take(500).collect();
        self.kind = kind;
        self.sort = sort;
        self.cursor = None;
        self.revision = None;
        self.items.clear();
        self.retained_bytes = 0;
        self.review = None;
        self.loading = true;
        self.error = None;
        let t = LibraryTicket {
            generation: self.generation.clone(),
            scope: self.scope,
            page: 0,
            revision: None,
        };
        self.pending = Some(t.clone());
        t
    }
    pub fn next_page(&mut self) -> Option<LibraryTicket> {
        if self.loading || self.cursor.is_none() {
            return None;
        }
        self.page += 1;
        self.loading = true;
        let t = LibraryTicket {
            generation: self.generation.clone(),
            scope: self.scope,
            page: self.page,
            revision: self.revision,
        };
        self.pending = Some(t.clone());
        Some(t)
    }
    pub fn request(&self, ticket: &LibraryTicket) -> WorkRequest {
        WorkRequest::LibraryRead(WorkLibraryRead {
            library_view: Some(self.library_view.clone()),
            revision: ticket.revision,
            cursor: if ticket.page == 0 {
                None
            } else {
                self.cursor.clone()
            },
            page_size: Some(100),
            query: Some(self.query.clone()),
            kind: self.kind.clone(),
            sort: Some(self.sort.clone()),
        })
    }
    pub fn is_current(&self, t: &LibraryTicket) -> bool {
        self.pending.as_ref() == Some(t) && self.generation == t.generation && self.scope == t.scope
    }
    pub fn accept_page(
        &mut self,
        t: &LibraryTicket,
        p: WorkLibraryPage,
    ) -> Result<(), &'static str> {
        if !self.is_current(t) {
            return Err("Stale Work query result");
        }
        if t.revision.is_some_and(|r| r != p.revision) {
            return Err("Work page revision changed");
        }
        if t.page > 0 && p.next_cursor.is_some() && p.next_cursor == self.cursor {
            return Err("Work page cursor did not advance");
        }
        let bytes = serde_json::to_vec(&p)
            .map_err(|_| "Invalid Work page")?
            .len();
        if p.items.len() > 100
            || bytes > WORK_INLINE_BYTES
            || p.next_cursor.as_ref().is_some_and(|s| !safe_id(s))
        {
            return Err("Work page exceeds bounds");
        }
        let mut ids: HashSet<String> = if t.page == 0 {
            HashSet::new()
        } else {
            self.items.iter().map(|i| i.id.clone()).collect()
        };
        let mut incoming = Vec::new();
        for v in p.items {
            let i: LibraryItem = serde_json::from_value(v).map_err(|_| "Invalid Work item")?;
            if !safe_id(&i.id)
                || !bounded_text(&i.title, 2000)
                || !bounded_text(&i.kind, 40)
                || !ids.insert(i.id.clone())
            {
                return Err("Invalid or duplicate Work item");
            }
            incoming.push(i);
        }
        let previous = if t.page == 0 { 0 } else { self.retained_bytes };
        if ids.len() > MAX_ROWS || previous + bytes > MAX_CACHE_BYTES {
            return Err("Work summary cache limit reached");
        }
        if t.page == 0 {
            self.items.clear();
        }
        self.items.extend(incoming);
        self.retained_bytes = previous + bytes;
        self.cursor = p.next_cursor;
        self.revision = Some(p.revision);
        self.loading = false;
        self.error = None;
        self.pending = None;
        if self.cursor.is_none()
            && self
                .selected
                .as_ref()
                .is_some_and(|id| !self.items.iter().any(|i| &i.id == id))
        {
            self.selected = None;
        }
        Ok(())
    }
    pub fn fail(&mut self, t: &LibraryTicket, error: &str) {
        if self.is_current(t) {
            self.loading = false;
            self.pending = None;
            self.error = Some(error.chars().take(1000).collect());
        }
    }
    pub fn status(&self) -> &str {
        if self.loading {
            "Loading Work…"
        } else if let Some(e) = &self.error {
            e
        } else if self.items.is_empty() {
            "No Work items match."
        } else {
            "Work library"
        }
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }
    pub fn scope(&self) -> u64 {
        self.scope
    }
    pub fn select(&mut self, id: &str) -> Result<WorkRequest, &'static str> {
        if !self.items.iter().any(|i| i.id == id) {
            return Err("Work item is not in the current library");
        }
        self.selected = Some(id.into());
        Ok(WorkRequest::ItemCommand(WorkItemCommand::Select {
            item_id: id.into(),
        }))
    }
    pub fn move_selection(&mut self, delta: isize) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let pos = self
            .selected
            .as_ref()
            .and_then(|id| self.items.iter().position(|i| &i.id == id))
            .unwrap_or(0);
        let pos = pos.saturating_add_signed(delta).min(self.items.len() - 1);
        let id = self.items[pos].id.clone();
        self.selected = Some(id.clone());
        Some(id)
    }
    pub fn duplicate_result(
        &mut self,
        source: &str,
        result: &Value,
    ) -> Result<String, &'static str> {
        let id = result
            .get("itemId")
            .or_else(|| result.get("item").and_then(|i| i.get("id")))
            .or_else(|| result.get("document").and_then(|d| d.get("id")))
            .and_then(Value::as_str)
            .ok_or("Duplicate has no identity")?;
        if id == source || !safe_id(id) {
            return Err("Duplicate must have a new identity");
        }
        self.selected = Some(id.into());
        Ok(id.into())
    }
    pub fn accept_templates(&mut self, result: &Value) -> Result<(), &'static str> {
        let values = result
            .get("templates")
            .and_then(Value::as_array)
            .ok_or("Invalid template catalog")?;
        if values.len() > 1000 {
            return Err("Template catalog exceeds bounds");
        }
        let mut ids = HashSet::new();
        let mut templates = vec![];
        for value in values {
            let t: TemplateSummary =
                serde_json::from_value(value.clone()).map_err(|_| "Invalid template")?;
            if !safe_id(&t.id)
                || !bounded_text(&t.title, 2000)
                || !bounded_text(&t.kind, 40)
                || !ids.insert(t.id.clone())
            {
                return Err("Invalid template identity");
            }
            templates.push(t);
        }
        self.templates = templates;
        Ok(())
    }
    pub fn visible_templates(&self, query: &str, favorites: bool) -> Vec<&TemplateSummary> {
        let q = query.to_lowercase();
        self.templates
            .iter()
            .filter(|t| (!favorites || t.favorite) && t.title.to_lowercase().contains(&q))
            .collect()
    }
    pub fn favorite_template(&self, id: &str, favorite: bool) -> Result<WorkRequest, &'static str> {
        if !self.templates.iter().any(|t| t.id == id) {
            return Err("Unknown template");
        }
        Ok(template_request(
            WorkTemplateAction::Favorite,
            Some(id.into()),
            Some(favorite),
        ))
    }
    pub fn set_review(&mut self, value: &Value, kind: WorkKind) -> Result<(), &'static str> {
        if serde_json::to_vec(&value["report"])
            .map_err(|_| "Invalid import review")?
            .len()
            > crate::work::limits::MAX_DOCUMENT_BYTES
        {
            return Err("Import review exceeds bounds");
        }
        let token = value["reviewToken"]
            .as_str()
            .filter(|s| safe_id(s))
            .ok_or("Missing import review token")?;
        let r = &value["report"];
        let unsupported = match value.get("unsupported") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("Invalid import support status"),
        };
        let reference_available = match value.get("referenceAvailable") {
            None => true,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("Invalid reference availability"),
        };
        let name = r["name"]
            .as_str()
            .filter(|s| bounded_text(s, 2000))
            .ok_or("Missing original file name")?;
        let texts = |v: &Value, warnings: bool| -> Result<Vec<String>, &'static str> {
            let entries = v.as_array().ok_or("Missing import limitations")?;
            if entries.len() > 2000 {
                return Err("Import warning count exceeds source bounds");
            }
            entries
                .iter()
                .map(|v| {
                    let message = if warnings { &v["message"] } else { v };
                    let message = message
                        .as_str()
                        .filter(|s| bounded_text(s, 4000))
                        .ok_or("Invalid import warning")?;
                    if warnings {
                        let labels: Vec<_> = ["surfaceId", "severity", "code"]
                            .iter()
                            .filter_map(|key| v[*key].as_str())
                            .collect();
                        if labels.iter().any(|label| !bounded_text(label, 256)) {
                            return Err("Invalid import warning metadata");
                        }
                        if !labels.is_empty() {
                            return Ok(format!("{}: {message}", labels.join(" · ")));
                        }
                    }
                    Ok(message.to_owned())
                })
                .collect()
        };
        self.review = Some(ImportReview {
            name: name.into(),
            format: r["format"]
                .as_str()
                .unwrap_or("Office")
                .chars()
                .take(40)
                .collect(),
            limitations: texts(&r["limitations"], false)?,
            warnings: texts(&r["warnings"], true)?,
            counts: [
                r["imported"]["surfaces"].as_u64().unwrap_or(0),
                r["imported"]["nodes"].as_u64().unwrap_or(0),
                r["imported"]["assets"].as_u64().unwrap_or(0),
            ],
            unsupported,
            reference_available,
            source_report: r.clone(),
            token: token.into(),
            kind,
            scope: self.scope,
            generation: self.generation.clone(),
        });
        Ok(())
    }
    pub fn take_review(
        &mut self,
        accept: bool,
        reference: bool,
    ) -> Result<WorkRequest, &'static str> {
        if accept && self.review.as_ref().is_some_and(|review| review.unsupported) {
            return Err("This import cannot create an editable or reference copy.");
        }
        if reference
            && self
                .review
                .as_ref()
                .is_some_and(|review| !review.supports_reference())
        {
            return Err("Visual reference import is available for PowerPoint only.");
        }
        let r = self
            .review
            .take()
            .ok_or("Import review expired; choose the source again")?;
        if r.generation != self.generation || r.scope != self.scope {
            return Err("Import review scope changed");
        }
        Ok(WorkRequest::ItemCommand(WorkItemCommand::ImportOffice {
            kind: Some(r.kind),
            item_id: None,
            review_token: Some(r.token),
            accept: Some(accept),
            reference: Some(reference),
        }))
    }
}

#[cfg(test)]
#[test]
fn repeated_work_page_cursor_is_rejected_without_losing_loaded_items() {
    let mut model = WorkLibraryModel::new("fixture");
    let first = model.refresh("", None, WorkSort::Updated);
    model.accept_page(&first, WorkLibraryPage {
        revision: Revision(1),
        items: vec![serde_json::json!({"id":"item-a","title":"A","kind":"document"})],
        next_cursor: Some("cursor-a".into()),
    }).unwrap();
    let next = model.next_page().unwrap();
    let result = model.accept_page(&next, WorkLibraryPage {
        revision: Revision(1), items: Vec::new(), next_cursor: Some("cursor-a".into()),
    });
    assert_eq!(result, Err("Work page cursor did not advance"));
    model.fail(&next, result.unwrap_err());
    assert!(!model.loading);
    assert_eq!(model.items.len(), 1);
    assert_eq!(model.items[0].id, "item-a");
    assert_eq!(model.cursor.as_deref(), Some("cursor-a"));
    let retry = model.next_page().unwrap();
    model.accept_page(&retry, WorkLibraryPage {
        revision: Revision(1),
        items: vec![serde_json::json!({"id":"item-b","title":"B","kind":"document"})],
        next_cursor: None,
    }).unwrap();
    assert_eq!(model.items.len(), 2);
    assert!(model.cursor.is_none());
}
pub fn template_request(
    action: WorkTemplateAction,
    id: Option<String>,
    favorite: Option<bool>,
) -> WorkRequest {
    WorkRequest::TemplatesCommand(WorkTemplateCommand::Templates {
        action: Some(action),
        item_id: None,
        template_id: id,
        favorite,
        title: None,
        category: None,
    })
}
