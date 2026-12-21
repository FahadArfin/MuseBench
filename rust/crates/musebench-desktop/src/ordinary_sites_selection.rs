//! Review changes against the full comparison. Filters and pagination never
//! renumber the rows sent to the Sites actor. Whole-version restores review
//! every changed path. Selective restores require a toggle for each removal.
use super::*;
use sha2::{Digest, Sha256};

pub(super) struct Manifest {
    pub(super) hash: String,
    files: usize,
    bytes: usize,
}

impl Comparison {
    // Reconstruct the same UTF-16 ordered manifest as the bundle reader using
    // only the reviewed file metadata. The actor independently hashes the bytes.
    pub(super) fn manifest(&self, target: impl Fn(usize) -> bool) -> Result<Manifest, String> {
        let mut paths = BTreeSet::new();
        let mut entries = Vec::new();
        let mut bytes = 0;
        for (index, row) in self.files.iter().enumerate() {
            let chosen = if target(index) {
                row.version_bytes.zip(row.version_sha256.as_ref())
            } else {
                row.draft_bytes.zip(row.draft_sha256.as_ref())
            };
            let Some((size, digest)) = chosen else { continue; };
            if !paths.insert(row.path.to_lowercase()) {
                return Err(format!("The selection would create two files named {}. Check uppercase and lowercase names.", visible_source_path(&row.path)));
            }
            entries.push((&row.path, size, digest));
            bytes += size;
        }
        for path in &paths {
            if path.match_indices('/').any(|(i, _)| paths.contains(&path[..i])) {
                return Err(format!("A file would block a folder needed by {}. Review the selected paths.", visible_source_path(path)));
            }
        }
        if !entries.iter().any(|(path, _, _)| path.as_str() == "index.html") {
            return Err("The local draft needs index.html.".into());
        }
        if entries.len() > SOURCE_FILES || bytes > 25 * 1024 * 1024 {
            return Err(format!("The resulting draft would have {} files and {bytes} bytes. Keep it within 200 files and 25 MiB.", entries.len()));
        }
        let encoded = serde_json::to_vec(&entries).map_err(|_| "Could not verify the file selection.")?;
        Ok(Manifest {
            hash: format!("{:x}", Sha256::digest(encoded)),
            files: entries.len(),
            bytes,
        })
    }

    fn changed_rows(&self, include_removals: bool) -> BTreeSet<usize> {
        self.files.iter().enumerate()
            .filter(|(_, row)| !row.same && (include_removals || row.version_bytes.is_some()))
            .map(|(i, _)| i)
            .collect()
    }

    fn summary(&self, indices: &BTreeSet<usize>) -> String {
        let count = |action: &str| indices.iter().filter(|&&i| self.files[i].action() == action).count();
        format!("{} selected · add {} · replace {} · remove {}", indices.len(),
            count("Add"), count("Replace"), count("Remove"))
    }
}

// Keep the visible step, its exact selection, and the reviewed bundles together.
// In particular, a delayed activation must never apply a newer selection.
#[derive(Clone)]
struct Step {
    review: String,
    selected: BTreeSet<usize>,
    offset: Option<usize>,
    list_offset: usize,
    changes_only: bool,
    whole: bool,
    single: Option<String>,
}

impl Step {
    fn new(c: &Comparison) -> Self {
        Self {
            review: c.review.clone(),
            selected: c.selected.clone(),
            offset: c.confirm_selected,
            list_offset: c.offset,
            changes_only: c.changes_only,
            whole: c.confirming,
            single: c.confirm_file.clone(),
        }
    }

    fn matches(&self, c: &Comparison) -> bool {
        self.review == c.review && self.selected == c.selected && self.offset == c.confirm_selected
            && self.list_offset == c.offset && self.changes_only == c.changes_only
            && self.whole == c.confirming && self.single == c.confirm_file
    }

    fn ready<T: SitesScreen>(&self, this: &T, w: &mut Window, cx: &mut Context<T>) -> bool {
        let site = this.site_state();
        if this.site_actions_blocked() || this.preview_active() || site.busy() || site.unknown
            || site.selected_dirty(cx) || site.composing(w, cx) {
            return false;
        }
        let Some(c) = site.comparison.as_ref().filter(|c| self.matches(c)) else { return false; };
        site.local_editor && site.source_owner().as_ref() == Some(&c.owner)
            && site.versions.as_ref().is_some_and(|(revision, rows)| {
                revision == &c.owner.revision && (!c.backup || rows.len() < 30)
                    && rows.iter().any(|v| v.id == c.version_id && v.hash == c.version_hash)
            })
    }
}

pub(super) fn restore_options<T: SitesScreen>(
    mut panel: Stateful<Div>, comparison: &Comparison, blocked: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let additions_and_replacements = comparison.changed_rows(false);
    if !additions_and_replacements.is_empty() && additions_and_replacements != comparison.selected {
        let step = Step::new(comparison);
        let label = if comparison.files.iter().any(|row| row.version_bytes.is_none()) {
            "Select all additions and replacements, keep draft-only files"
        } else {
            "Select all additions and replacements"
        };
        panel = panel.child(Button::new("ordinary.sites.selection.keep-draft-only")
            .label(label).on_activate(blocked, cx.listener(move |this, _, w, cx| {
                if !step.ready(this, w, cx) { return; }
                if let Some(c) = &mut this.site_state_mut().comparison {
                    c.cancel_restore();
                    c.selected = additions_and_replacements.clone();
                    cx.notify();
                }
            })));
    }
    if !comparison.selected.is_empty() { return panel; }
    let step = Step::new(comparison);
    let label = format!("Review all changes to restore version {}…", comparison.number);
    panel.child(Button::new("ordinary.sites.comparison.restore")
        .label(label).on_activate(blocked, cx.listener(move |this, _, w, cx| {
            if !step.ready(this, w, cx) { return; }
            if let Some(c) = &mut this.site_state_mut().comparison {
                c.cancel_restore();
                c.clear_diff();
                c.confirming = true;
                c.confirm_selected = Some(0);
                cx.notify();
            }
        })))
}

pub(super) fn toggle<T: SitesScreen>(
    comparison: &Comparison, index: usize, row: &FileChange, blocked: bool, cx: &mut Context<T>,
) -> Div {
    let step = Step::new(comparison);
    let selected = comparison.selected.contains(&index);
    let path = visible_source_path(&row.path);
    let label = if selected {
        format!("Deselect {path}")
    } else if row.version_bytes.is_none() {
        format!("Select removal of {path} from the local draft")
    } else {
        format!("Select {path} from version {}", comparison.number)
    };
    let id = SharedString::from(format!("ordinary.sites.selection.toggle.{index}"));
    div().child(Button::new(id).label(label).on_activate(blocked, cx.listener(move |this, _, w, cx| {
        if !step.ready(this, w, cx) { return; }
        let Some(c) = &mut this.site_state_mut().comparison else { return; };
        if !c.files.get(index).is_some_and(|f| !f.same && (f.version_bytes.is_some() || f.path != "index.html")) {
            return;
        }
        c.cancel_restore();
        if selected { c.selected.remove(&index); } else { c.selected.insert(index); }
        cx.notify();
    })))
}

pub(super) fn controls<T: SitesScreen>(
    comparison: &Comparison, busy: bool, blocked: bool, cx: &mut Context<T>,
) -> Div {
    let summary = comparison.summary(&comparison.selected);
    let mut panel = div().flex().flex_col().gap_1()
        .child(div().id("ordinary.sites.selection.summary").role(Role::Label)
            .aria_value(summary.clone()).child(summary));
    let step = Step::new(comparison);
    match comparison.manifest(|i| comparison.selected.contains(&i)) {
        Err(reason) => panel = panel.child(reason),
        Ok(plan) => {
            let start = step.clone();
            panel = panel.child(format!("Resulting draft · {} files · {} bytes", plan.files, plan.bytes))
                .child(Button::new("ordinary.sites.selection.review").label("Review selected changes…")
                    .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        if !start.ready(this, w, cx) { return; }
                        if let Some(c) = &mut this.site_state_mut().comparison {
                            c.cancel_restore();
                            c.clear_diff();
                            c.confirm_selected = Some(0);
                            cx.notify();
                        }
                    })));
        }
    }
    panel.child(Button::new("ordinary.sites.selection.clear").label("Clear selection")
        .on_activate(busy, cx.listener(move |this, _, _, cx| {
            if let Some(c) = this.site_state_mut().comparison.as_mut().filter(|c| step.matches(c)) {
                c.cancel_restore();
                c.selected.clear();
                cx.notify();
            }
        })))
}

pub(super) fn review<T: SitesScreen>(
    mut panel: Stateful<Div>, comparison: &Comparison, offset: usize, notice: &'static str,
    busy: bool, blocked: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let step = Step::new(comparison);
    let indices = if step.whole { comparison.changed_rows(true) } else { step.selected.clone() };
    let end = (offset + SOURCE_PAGE).min(indices.len());
    let title = format!("Review changes from version {} · files {}–{} of {}",
        comparison.number, offset + 1, end, indices.len());
    panel = panel.child(div().id("ordinary.sites.selection.heading").role(Role::Heading)
            .aria_label(title.clone()).child(title))
        .child(comparison.summary(&indices))
        .child(if step.whole {
            "Full restore replaces the local draft with this version. Files listed for removal will only remain in saved history."
        } else {
            "Unselected files stay in the local draft. Links in those files will not be updated."
        })
        .child(notice);
    for &index in indices.iter().skip(offset).take(SOURCE_PAGE) {
        let row = &comparison.files[index];
        let path = visible_source_path(&row.path);
        let detail = match (row.draft_bytes, row.version_bytes) {
            (Some(before), Some(after)) => format!("Replace {path} · {before} → {after} bytes"),
            (None, Some(after)) => format!("Add {path} · {after} bytes"),
            (Some(before), None) => format!("Remove {path} · {before} bytes · only in the local draft"),
            (None, None) => continue,
        };
        panel = panel.child(div().id(SharedString::from(format!("ordinary.sites.selection.file.{index}")))
            .role(Role::Label).aria_value(detail.clone()).child(detail));
    }
    for (id, label, next) in [
        ("ordinary.sites.selection.cancel", if step.whole { "Back to comparison" } else { "Change selection" }, None),
        ("ordinary.sites.selection.previous", "Previous changes", offset.checked_sub(SOURCE_PAGE)),
        ("ordinary.sites.selection.next", "Next changes", (end < indices.len()).then_some(end)),
    ] {
        if next.is_none() && id != "ordinary.sites.selection.cancel" { continue; }
        let current = step.clone();
        panel = panel.child(Button::new(id).label(label).on_activate(busy, cx.listener(move |this, _, _, cx| {
            if let Some(c) = this.site_state_mut().comparison.as_mut().filter(|c| current.matches(c)) {
                if next.is_none() { c.cancel_restore(); } else { c.confirm_selected = next; }
                cx.notify();
            }
        })));
    }
    if end < indices.len() || indices.is_empty() { return panel; }
    let plan = match comparison.manifest(|i| indices.contains(&i)) {
        Err(reason) => return panel.child(reason),
        Ok(plan) => plan,
    };
    let removals: Vec<_> = indices.iter().copied()
        .filter(|&i| comparison.files[i].version_bytes.is_none()).collect();
    if step.whole {
        if plan.hash != comparison.version_hash {
            return panel.child("The reviewed changes do not match the saved version. Compare again.");
        }
        let label = if removals.is_empty() {
            format!("Confirm local restore of version {}", comparison.number)
        } else {
            format!("Confirm full restore of version {} and remove {} draft-only files",
                comparison.number, removals.len())
        };
        return panel.child(format!("Resulting draft · {} files · {} bytes", plan.files, plan.bytes))
            .child(Button::new("ordinary.sites.comparison.restore.confirm").label(label)
            .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                if !step.ready(this, w, cx) { return; }
                let Some(c) = this.site_state().comparison.as_ref() else { return; };
                if c.changed_rows(true) != indices || !c.selected.is_empty() { return; }
                let request = json!({
                    "operation":"restoreDraft", "id":c.owner.id, "draftHash":c.owner.draft_hash,
                    "revision":c.owner.revision, "versionId":c.version_id, "versionHash":c.version_hash,
                    "review":c.review, "indices":indices, "removals":removals, "resultHash":plan.hash
                });
                let purpose = Purpose::RestoreDraft {
                    owner:c.owner.clone(), hash:c.version_hash.clone(), part:None,
                };
                this.start_site(request, purpose);
                cx.notify();
            })));
    }
    let label = if removals.is_empty() {
        "Confirm selected changes to the local draft".to_owned()
    } else {
        format!("Confirm selected changes including {} local file removals", removals.len())
    };
    let target = FileRestore {
        path: None,
        indices: Some(step.selected.iter().copied().collect()),
        removals: Some(removals),
        result_hash: plan.hash,
        version_hash: comparison.version_hash.clone(),
        review: comparison.review.clone(),
        open: "index.html".to_owned(),
    };
    panel.child(Button::new("ordinary.sites.selection.apply").label(label)
        .on_activate(blocked, cx.listener(move |this, _, w, cx| {
            if !step.ready(this, w, cx) { return; }
            let Some(c) = this.site_state().comparison.as_ref() else { return; };
            let request = json!({
                "operation":"restoreFiles", "id":c.owner.id, "draftHash":c.owner.draft_hash,
                "revision":c.owner.revision, "versionId":c.version_id, "versionHash":target.version_hash,
                "review":target.review, "indices":target.indices, "removals":target.removals,
                "resultHash":target.result_hash
            });
            let purpose = Purpose::RestoreDraft {
                owner:c.owner.clone(), hash:c.version_hash.clone(), part:Some(target.clone()),
            };
            this.start_site(request, purpose);
            cx.notify();
        })))
}
