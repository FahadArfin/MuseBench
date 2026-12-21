//! Explicit local choices remain bound to one retained, rechecked three-way image.
use super::*;
const MAX_REVIEW: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DraftResolution {
    Original,
    Candidate,
    Combined,
    DeleteOriginal,
    DeleteCandidate,
    Unresolved,
}
/// Only this explicit chooser receives draft contents; no identifiers or raw controls.
pub struct DraftConflict {
    pub base: String,
    pub original: String,
    pub candidate: String,
    pub combined: Option<String>,
    pub original_deleted: bool,
    pub candidate_deleted: bool,
}
impl DraftConflict {
    pub const MAX_CODE_POINTS_PER_SIDE: usize = 4096;
}
pub struct DraftConflictReview {
    review: MigrationReview,
    selected: PathBuf,
    keys: Vec<String>,
    conflicts: Vec<DraftConflict>,
    withheld_conflicts: usize,
    over_limit: usize,
    expires: Instant,
}
fn reviewable(draft: Option<&code_draft_review::Draft>) -> bool {
    draft.is_none_or(|draft| {
        let limit = DraftConflict::MAX_CODE_POINTS_PER_SIDE;
        draft.text_only()
            && draft.text().is_some_and(|text| text.chars().take(limit + 1).count() <= limit)
    })
}

fn display(draft: Option<&code_draft_review::Draft>) -> Option<String> {
    if !reviewable(draft) {
        return None;
    }
    let Some(draft) = draft else {
        return Some("ABSENT - no saved draft row.".into());
    };
    let stored = draft.stored();
    let escape = |value: &str| {
        value
            .chars()
            .flat_map(char::escape_default)
            .collect::<String>()
    };
    let text = draft.text()?;
    let code_points = text.chars().count();
    let utf16 = text.encode_utf16().count();
    let bytes = text.len();
    let text = escape(text);
    let mode = escape(stored["mode"].as_str()?);
    let timestamp = stored["updatedAt"]
        .as_str()
        .map(escape)
        .map(|v| format!("\"{v}\""))
        .unwrap_or("not stored".into());
    Some(format!(
        "Length: {code_points} Unicode code points, {utf16} UTF-16 code units, {bytes} UTF-8 bytes\nMode: \"{mode}\"\nTimestamp: {timestamp}\nText: \"{text}\""
    ))
}
// Compare whole lines. Splitting on LF alone retains CRs and the final empty
// field so joining untouched lines preserves even mixed line endings exactly.
// A branch spanning several edits claims everything between them. Keep the
// original two choices if those spans touch or the mode changed.
fn combined_draft(
    base: Option<&code_draft_review::Draft>,
    left: Option<&code_draft_review::Draft>,
    right: Option<&code_draft_review::Draft>,
) -> Option<code_draft_review::Draft> {
    let (base, left, right) = (base?, left?, right?);
    let mode = &base.stored()["mode"];
    for row in [base, left, right] {
        if !reviewable(Some(row)) || &row.stored()["mode"] != mode { return None; }
    }
    let lines = base.text()?.split('\n').collect::<Vec<_>>();
    let change = |text: &str| {
        let other = text.split('\n').collect::<Vec<_>>();
        let start = lines.iter().zip(&other).take_while(|(a,b)| a == b).count();
        let suffix = lines[start..].iter().rev().zip(other[start..].iter().rev())
            .take_while(|(a,b)| a == b).count();
        (start, lines.len() - suffix, other[start..other.len()-suffix].iter()
            .map(|s| s.to_string()).collect::<Vec<_>>())
    };
    let mut edits = [change(left.text()?), change(right.text()?)];
    edits.sort_by_key(|e| e.0);
    if edits[0].1 >= edits[1].0 || edits.iter().any(|(a,b,replacement)| a == b && replacement.is_empty()) {
        return None;
    }
    let mut output = lines.into_iter().map(str::to_owned).collect::<Vec<_>>();
    for (start, end, replacement) in edits.into_iter().rev() {
        output.splice(start..end, replacement);
    }
    let text = output.join("\n");
    if text.is_empty() || [base, left, right].iter().any(|d| d.text() == Some(text.as_str())) { return None; }
    let result = base.combined_text(&text)?;
    reviewable(Some(&result)).then_some(result)
}

fn supported(review: &MigrationReview) -> bool {
    supported_rehearsal(&review.manifest)
        && !review._reader.draft_reconciliation.blocked
        && review._reader.draft_reconciliation.matching_pointers == 1
        && review._reader.draft_reconciliation.candidates.len() == 1
        && review._reader.sealed_code_drafts.is_some()
}
pub fn prepare_draft_conflicts(selected: &Path) -> Result<DraftConflictReview> {
    let review = review_selected_mode(selected, true, true, true)?;
    if !supported(&review) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let base = review
        ._reader
        .sealed_code_drafts
        .as_ref()
        .ok_or(StorageError("UNSUPPORTED"))?;
    let branches = &review._reader.draft_reconciliation.candidates[0];
    let mut keys = Vec::new();
    let mut conflicts = Vec::new();
    let mut withheld_conflicts = 0;
    let mut over_limit = 0;
    for key in base
        .keys()
        .chain(branches.original.keys())
        .chain(branches.candidate.keys())
        .collect::<BTreeSet<_>>()
    {
        let (b, l, r) = (
            base.get(key),
            branches.original.get(key),
            branches.candidate.get(key),
        );
        if l == r || l == b || r == b {
            continue;
        }
        // Count without retaining or formatting any further draft contents.
        if [b, l, r].into_iter().any(|side| !reviewable(side)) {
            withheld_conflicts += 1;
            continue;
        }
        if keys.len() == MAX_REVIEW {
            over_limit += 1;
            continue;
        }
        let (Some(base), Some(original), Some(candidate)) = (display(b), display(l), display(r))
        else {
            withheld_conflicts += 1;
            continue;
        };
        keys.push(key.clone());
        conflicts.push(DraftConflict {
            base,
            original,
            candidate,
            combined: combined_draft(b, l, r).and_then(|value| display(Some(&value))),
            original_deleted: l.is_none(),
            candidate_deleted: r.is_none(),
        });
    }
    Ok(DraftConflictReview {
        selected: selected.to_path_buf(),
        review,
        keys,
        conflicts,
        withheld_conflicts,
        over_limit,
        expires: Instant::now() + Duration::from_secs(15 * 60),
    })
}
impl DraftConflictReview {
    /// Counts for conflicting drafts alone. No row identifiers leave the review.
    pub fn withheld_conflicts(&self) -> (usize, usize) {
        (self.withheld_conflicts, self.over_limit)
    }
    pub fn remaining_seconds(&self) -> u64 {
        self.expires.saturating_duration_since(Instant::now()).as_secs()
    }
    pub fn conflicts(&self) -> &[DraftConflict] {
        &self.conflicts
    }
    /// Consumes the retained review. A choice cannot be replayed against a new image.
    pub fn resolve(self, choices: &[DraftResolution]) -> Result<DraftReconciliation> {
        if choices.len() != self.keys.len() || Instant::now() >= self.expires {
            return Err(StorageError("STALE_OWNER"));
        }
        // Human review time is not an I/O deadline. The fresh bounded read below
        // retains the SAME exclusive lease and original guards throughout.
        self.review._reader.owner.verify()?;
        self.review._source.verify(&self.review._reader.owner)?;
        let mut fresh = review_with_owner(
            &self.selected,
            true,
            true,
            self.review._reader.owner.clone(),
        )
        .map_err(|_| StorageError("STALE_OWNER"))?;
        if !supported(&fresh)
            || fresh.source_hash != self.review.source_hash
            || fresh._reader.decision_evidence.is_none()
            || fresh._reader.decision_evidence != self.review._reader.decision_evidence
        {
            return Err(StorageError("STALE_OWNER"));
        }
        let base = fresh
            ._reader
            .sealed_code_drafts
            .as_ref()
            .ok_or(StorageError("UNSUPPORTED"))?;
        let branches = fresh
            ._reader
            .draft_reconciliation
            .candidates
            .pop()
            .ok_or(StorageError("UNSUPPORTED"))?;
        let mut selection = select(base, &branches.original, &branches.candidate)?;
        let all_keys = base
            .keys()
            .chain(branches.original.keys())
            .chain(branches.candidate.keys())
            .collect::<BTreeSet<_>>();
        let (mut original, mut candidate, mut deletions, mut unresolved) = (0, 0, 0, 0);
        let mut combined = 0;
        for (key, decision) in all_keys.into_iter().zip(selection.decisions.iter_mut()) {
            let (b, l, r) = (
                base.get(key),
                branches.original.get(key),
                branches.candidate.get(key),
            );
            let outcome = decision["outcome"]
                .as_str()
                .ok_or(StorageError("INVALID"))?;
            if outcome == "withheld-attachments" {
                continue;
            }
            if [b, l, r].into_iter().any(|side| !reviewable(side)) {
                match outcome {
                    "withheld-divergent" => selection.divergent -= 1,
                    "withheld-edit-delete" => selection.edit_delete -= 1,
                    "unambiguous-deletion" => selection.deleted -= 1,
                    _ => {}
                }
                selection.selected.remove(key);
                selection.withheld_display += 1;
                decision["outcome"] = json!("withheld-display-bound");
                continue;
            }
            let Some(index) = self.keys.iter().position(|k| k == key) else {
                continue;
            };
            if !matches!(outcome, "withheld-divergent" | "withheld-edit-delete") {
                return Err(StorageError("STALE_OWNER"));
            }
            if choices[index] == DraftResolution::Combined {
                let merged = combined_draft(b, l, r).ok_or(StorageError("INVALID"))?;
                let preview = self.conflicts[index].combined.as_ref().ok_or(StorageError("INVALID"))?;
                if outcome != "withheld-divergent" || display(Some(&merged)).as_ref() != Some(preview) {
                    return Err(StorageError("STALE_OWNER"));
                }
                selection.divergent -= 1;
                selection.selected.insert(key.clone(), merged);
                combined += 1;
                decision["outcome"] = json!("explicit-combined-lines");
                decision["chosenSide"] = json!("both");
                continue;
            }
            let (side, name, explicit_delete) = match choices[index] {
                DraftResolution::Combined => return Err(StorageError("INVALID")),
                DraftResolution::Unresolved => {
                    unresolved += 1;
                    decision["outcome"] = json!("withheld-user-unresolved");
                    continue;
                }
                DraftResolution::Original => (l, "original", false),
                DraftResolution::Candidate => (r, "candidate", false),
                DraftResolution::DeleteOriginal => (l, "original", true),
                DraftResolution::DeleteCandidate => (r, "candidate", true),
            };
            if side.is_none() != explicit_delete {
                return Err(StorageError("INVALID"));
            }
            if outcome == "withheld-divergent" {
                selection.divergent -= 1;
            } else {
                selection.edit_delete -= 1;
            }
            if name == "original" {
                original += 1;
            } else {
                candidate += 1;
            }
            if let Some(draft) = side {
                selection.selected.insert(key.clone(), draft.clone());
                decision["outcome"] = json!("explicit-selected-text");
            } else {
                deletions += 1;
                decision["outcome"] = json!("explicit-source-deletion");
            }
            decision["chosenSide"] = json!(name);
        }
        let summary = json!({"reviewed":choices.len(),"original":original,"candidate":candidate,"combined":combined,"explicitDeletions":deletions,"unresolved":unresolved,"withheldDisplay":selection.withheld_display,"rechecked":"same-lease-all-observed-file-identities-hashes-and-directory-membership","displayEncoding":"ASCII escaped full text, mode and original timestamp; no truncation"});
        // Both generations of input handles remain held until publication ends.
        let result = publish_selection(fresh, branches, selection, Some(summary));
        drop(self);
        result
    }
}
