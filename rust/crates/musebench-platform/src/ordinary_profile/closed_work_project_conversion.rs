use super::*;
use musebench_core::work::project_conversion::{self, Converted, Options};

pub struct WorkConversionReview {
    item: String,
    revision: Option<u64>,
    source_hash: [u8; 32],
    proposal: Converted,
}
impl WorkConversionReview {
    pub fn title(&self) -> &str {
        self.proposal.document["title"].as_str().unwrap_or("")
    }
    pub fn kind(&self) -> &str {
        self.proposal.document["kind"].as_str().unwrap_or("")
    }
    pub fn asset_count(&self) -> usize {
        self.proposal.document["assets"]
            .as_array()
            .map_or(0, Vec::len)
    }
    pub fn report(&self) -> &Value {
        &self.proposal.report
    }
}
// Preserve an allocator failure independently of malformed source content.
fn convert_with_allocator(
    doc: &Value,
    options: &Options,
    at: &str,
    mut allocate: impl FnMut() -> Result<String>,
) -> Result<Converted> {
    let mut allocation_error = None;
    let result = project_conversion::convert(doc, options, || match allocate() {
        Ok(id) => Some(id),
        Err(error) => { allocation_error = Some(error); None }
    }, at);
    result.map_err(|_| allocation_error.unwrap_or(Compatibility))
}

impl OrdinaryWorkLibrary {
    pub fn conversion_sources(&self, id: &str, revision: u64) -> Result<Vec<(String, String)>> {
        let source = self.current_revision(id, revision)?;
        let doc: Value = serde_json::from_slice(&source.snapshot.bytes).map_err(|_| Rejected)?;
        project_conversion::sources(&doc).map_err(|_| Compatibility)
    }
    pub fn review_conversion(
        &self,
        id: &str,
        revision: u64,
        opt: &Options,
    ) -> Result<WorkConversionReview> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let source = self.current_revision(id, revision)?;
        let doc: Value = serde_json::from_slice(&source.snapshot.bytes).map_err(|_| Rejected)?;
        let proposal = convert_with_allocator(&doc, opt, &save::utc(), save::random_uuid)?;
        Ok(WorkConversionReview {
            item: id.into(),
            revision: Some(revision),
            source_hash: Sha256::digest(&source.snapshot.bytes).into(),
            proposal,
        })
    }
    pub fn review_legacy_conversion(
        &self,
        item: &str,
        digest: [u8; 32],
        choice: musebench_core::work::legacy_project_conversion::Choice,
    ) -> Result<WorkConversionReview> {
        use musebench_core::work::{legacy_project_conversion, WorkContext};
        let (artifact, _cache, _source) = self.pinned_legacy_selection(item, digest)?;
        let mut ctx = WorkContext {
            now: save::utc(),
            ids: vec![],
            next_id: 0,
        };
        loop {
            let next = ctx.ids.len().max(16) * 2;
            // Original v2 allows at most 5000 document blocks or 500 slides.
            if next > 8192 {
                return Err(Compatibility);
            }
            for _ in ctx.ids.len()..next {
                ctx.ids.push(save::random_uuid()?);
            }
            ctx.next_id = 0;
            match legacy_project_conversion::convert(&artifact, item, choice, &mut ctx) {
                Ok(proposal) => {
                    return Ok(WorkConversionReview {
                        item: item.into(),
                        revision: None,
                        source_hash: digest,
                        proposal,
                    })
                }
                Err(e) if e.code.as_deref() == Some("ID_SEQUENCE_EXHAUSTED") => continue,
                Err(_) => return Err(Compatibility),
            }
        }
    }
    pub fn create_converted_project(
        &mut self,
        _package: &WorkPackage,
        review: &WorkConversionReview,
        current: impl Fn() -> bool,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.create_reviewed_conversion(review, &current)
    }
    #[cfg(test)]
    pub(in super::super::super) fn fixture_convert_project(
        &mut self,
        review: &WorkConversionReview,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.create_reviewed_conversion(review, &|| true)
    }
    fn create_reviewed_conversion(
        &mut self,
        review: &WorkConversionReview,
        current: &impl Fn() -> bool,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        if self.write_unknown {
            return Err(Unknown);
        }
        if !current() {
            return Err(Rejected);
        }
        let Some(revision) = review.revision else {
            let (_artifact, _cache, _source) =
                self.pinned_legacy_selection(&review.item, review.source_hash)?;
            let project = super::rebase::Project {
                versions: vec![review.proposal.document.clone()],
                media: vec![],
                report: Some(review.proposal.report.clone()),
            };
            return self.create_transferred(&project, current);
        };
        let (mut project, _source_files) = {
            let original = self.current_revision(&review.item, revision)?;
            if <[u8; 32]>::from(Sha256::digest(&original.snapshot.bytes)) != review.source_hash {
                return Err(Rejected);
            }
            let project = self.copy_reviewed_data(
                &review.item,
                review.proposal.document.clone(),
                review.title(),
                current,
            )?;
            (project, (original.pointer, original.snapshot))
        };
        project.report = Some(review.proposal.report.clone());
        self.create_transferred(&project, current)
    }
    pub fn conversion_report(&self, id: &str, revision: u64) -> Result<Option<Value>> {
        let _source = self.current_revision(id, revision)?;
        let filename = format!(
            "work/studio/conversion-reports/{:x}.json",
            Sha256::digest(id)
        );
        let file = match self.file(&filename, 1024 * 1024 + 2048) {
            Ok(f) => f,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let entry: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
        let fields = |v: &Value, names: &[&str]| {
            v.as_object().is_some_and(|m| {
                m.len() == names.len() && m.keys().all(|k| names.contains(&k.as_str()))
            })
        };
        if !fields(&entry, &["version", "itemId", "createdAt", "report"])
            || entry["version"] != 1
            || entry["itemId"] != id
            || entry["createdAt"]
                .as_str()
                .is_none_or(|s| s.len() > 40 || !s.contains('T'))
        {
            return Err(Compatibility);
        }
        let r = &entry["report"];
        if !fields(
            r,
            &[
                "sourceItemId",
                "sourceRevision",
                "conversion",
                "attributions",
                "losses",
                "notes",
            ],
        ) || !r["sourceItemId"]
            .as_str()
            .is_some_and(musebench_core::protocol::valid_identifier)
            || r["sourceRevision"]
                .as_u64()
                .is_none_or(|v| v > 9_007_199_254_740_991)
            || r["conversion"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty() || s.encode_utf16().count() > 160)
        {
            return Err(Compatibility);
        }
        for k in ["attributions", "losses", "notes"] {
            if !r[k].as_array().is_some_and(|a| {
                a.len() <= 1000
                    && a.iter().all(|v| {
                        v.as_str().is_some_and(|s| {
                            s.encode_utf16().count() <= 100000
                                && !s
                                    .chars()
                                    .any(|c| c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
                        })
                    })
            }) {
                return Err(Compatibility);
            }
        }
        Ok(Some(r.clone()))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn conversion_distinguishes_identity_allocation_failure_from_invalid_source() {
    use serde_json::json;
    use musebench_core::work::{create_work_document, WorkContext};
    let mut context = WorkContext {
        now: "2026-01-01T00:00:00.000Z".into(),
        ids: (1..40).map(|i| format!("00000000-0000-4000-8000-{i:012}")).collect(),
        next_id: 0,
    };
    let source = create_work_document("document", Some(&json!({
        "id":"00000000-0000-4000-8000-000000000100", "title":"Fixture"
    })), &mut context).unwrap();
    let options = Options { target: project_conversion::Target::Slides, copy_media: false,
        classic: false, selected: Default::default() };
    let mut attempted = false;
    let result = convert_with_allocator(&source, &options, &context.now, || {
        attempted = true; Err(Rejected)
    });
    assert!(attempted);
    assert!(matches!(result, Err(Rejected)));
    assert!(matches!(convert_with_allocator(&json!({}), &options, &context.now, || Err(Rejected)),
        Err(Compatibility)));
}
