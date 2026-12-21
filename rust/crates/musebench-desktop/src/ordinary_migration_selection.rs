//! Every selection is made against one immutable migration review. Work
//! references are transitive, and valid documents can reference each other.
use super::*;
use musebench_platform::storage::LocalMigrationChoice;
use std::collections::{BTreeMap, BTreeSet};

fn label(choice: &LocalMigrationChoice) -> String {
    // Titles can be duplicated. Keep the full item key in both reviews.
    let raw = if let Some(key) = choice.id.strip_prefix("work:") {
        format!("{} [{key}]", choice.label)
    } else { choice.label.clone() };
    raw.chars().flat_map(|ch| {
        if ch.is_control() || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
            ch.escape_unicode().collect::<Vec<_>>()
        } else { vec![ch] }
    }).collect()
}

// Return the root first, each required item once, and nothing else. A
// missing source disables only its dependents. Never substitute by title.
fn group(
    index: usize, choices: &[LocalMigrationChoice], lookup: &BTreeMap<&str, usize>,
) -> Option<Vec<usize>> {
    let mut seen = BTreeSet::from([index]);
    let mut queue = vec![index];
    let mut cursor = 0;
    while cursor < queue.len() {
        let item = choices.get(queue[cursor])?;
        for id in item.required_ids() {
            let next = *lookup.get(id.as_str())?;
            if seen.insert(next) { queue.push(next); }
        }
        cursor += 1;
    }
    Some(queue)
}

// Bulk approval is restricted to a complete Work dependency graph. A
// disconnected item with a missing original cannot block other documents.
fn review_work(
    choices: &[LocalMigrationChoice],
    lookup: &BTreeMap<&str, usize>,
    selected: &mut BTreeSet<usize>,
) -> Option<bool> {
    let work: Vec<_> = choices.iter().enumerate()
        .filter(|(_, c)| c.id.starts_with("work:")).collect();
    if work.len() < 2 { return Some(false); }
    let title = "Review Work documents";
    let prompt = format!(
        "Review {} Work items together?\n\nYes shows every item and its details before you decide whether to include all available items or skip Work. No lets you choose individually.\n\nOther stores have separate choices. Cancel or Escape stops the migration.",
        work.len()
    );
    let style = MB_YESNOCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION;
    match conflict_dialog(title, &prompt, style) {
        IDYES => {}
        IDNO => return Some(false),
        _ => return None,
    }
    let mut available = Vec::new();
    let mut details = String::new();
    let mut missing = Vec::new();
    for (index, choice) in work {
        if group(index, choices, lookup).is_some_and(|required|
            required.iter().all(|&i| choices[i].id.starts_with("work:"))
        ) {
            available.push(index);
            details.push_str(&format!("\n\n{}\n{}", label(choice), choice.detail));
        } else {
            missing.push(label(choice));
        }
    }
    let mut review = format!("Available Work items • {}{details}", available.len());
    if !missing.is_empty() {
        review.push_str(&format!(
            "\n\nUnavailable Work items • {}\nA linked original is missing or unavailable. Export these again with their source documents and revisions.\n\n{}",
            missing.len(), missing.join("\n")
        ));
    }
    if !show_migration_pages(title, &review) { return None; }
    if available.is_empty() { return Some(true); }
    let prompt = format!(
        "Include all {} available Work items together?\n\n{} unavailable items will stay behind. No skips all Work items. Cancel or Escape stops the migration.",
        available.len(), missing.len()
    );
    match conflict_dialog(title, &prompt, style) {
        IDYES => selected.extend(available),
        IDNO => {}
        _ => return None,
    }
    Some(true)
}

// Templates are optional and must be offered only after the Code store has
// been reviewed, regardless of the order in which exports listed their rows.
fn review_order<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<usize> {
    let (mut normal, templates): (Vec<_>, Vec<_>) = ids.into_iter().enumerate()
        .partition(|(_, id)| *id != "code-schedule-templates");
    normal.extend(templates);
    normal.into_iter().map(|(index, _)| index).collect()
}

pub(super) fn choose(choices: &[LocalMigrationChoice]) -> Option<Vec<String>> {
    let lookup: BTreeMap<_,_> = choices.iter().enumerate().map(|(i,c)| (c.id.as_str(), i)).collect();
    if choices.len() > 128 || lookup.len() != choices.len() || lookup.contains_key("") {
        conflict_dialog("Migration unavailable", "The store choices are incomplete, ambiguous or exceed the review limit.", MB_OK | MB_ICONWARNING);
        return None;
    }
    let mut selected = BTreeSet::new();
    let mut work_reviewed = None;
    for index in review_order(choices.iter().map(|choice| choice.id.as_str())) {
        let choice = &choices[index];
        if selected.contains(&index) { continue; }
        if choice.id.starts_with("work:") {
            if work_reviewed.is_none() {
                work_reviewed = Some(review_work(choices, &lookup, &mut selected)?);
            }
            if work_reviewed == Some(true) { continue; }
        }
        let templates = choice.id == "code-schedule-templates";
        if templates && !lookup.get("code-detached").is_some_and(|i| selected.contains(i)) { continue; }
        let title = format!("Store choice {} of {}", index + 1, choices.len());
        let Some(required) = group(index, choices, &lookup) else {
            let message = format!("{}\n\nA linked original is missing or unavailable for migration. This item will be left out. Include its source document and revision in a new export to recover it.", label(choice));
            if !show_migration_pages("Linked Work item unavailable", &message) { return None; }
            continue;
        };
        // Personal pins must be selected in their own review, never pulled in
        // as a dependency of a different store.
        if choice.id != "personal-pins" && required.iter().any(|&i| choices[i].id == "personal-pins" && !selected.contains(&i)) {
            if !show_migration_pages("Store unavailable", "This store requires personal pins, which must be selected separately. Review personal pins first or leave this store out.") { return None; }
            continue;
        }
        let proposed: Vec<usize> = required.into_iter().filter(|i| !selected.contains(i)).collect();
        let mut detail = format!("Store: {}\n\n{}", label(choice), choice.detail);
        if choice.id == "personal-pins" {
            detail.push_str("\n\nPersonal pins keep their original account identifiers and appear for matching accounts. This transfer does not sign you in or transfer remote provider data or chats. Include them only if you want to copy the reviewed pins.");
        }
        if proposed.len() > 1 {
            detail.push_str("\n\nThe following linked documents must travel with this item, including any previously skipped. Choosing No skips this group and leaves prior selections alone.");
            for &i in &proposed[1..] {
                detail.push_str(&format!("\n\n{}\n{}", label(&choices[i]), choices[i].detail));
            }
        }
        if !show_migration_pages(&title, &detail) { return None; }
        let (question, default_button) = if templates {
            ("Copy eligible schedule templates paused?\n\nChoose No to migrate Code without any schedules. Cancel or Escape stops the migration.".into(), MB_DEFBUTTON2)
        } else if proposed.len() > 1 {
            (format!("Include all {} reviewed Work items together?\n\nNo skips these additions. Cancel or Escape stops the migration.", proposed.len()), MB_DEFBUTTON2)
        } else {
            ("Include the store just reviewed in the native destination?\n\nYes includes it. No skips it. Cancel or Escape stops the migration.".into(), MB_DEFBUTTON3)
        };
        match conflict_dialog(&title, &question, MB_YESNOCANCEL | default_button | MB_ICONINFORMATION) {
            IDYES => selected.extend(proposed),
            IDNO => {}
            _ => return None,
        }
    }
    Some(selected.into_iter().map(|i| choices[i].id.clone()).collect())
}

fn category_coverage(ids: &[&str], selected: &[String]) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    rows.push("\nCategory coverage".into());
    for (name, matches) in [
        ("Code", &["code-detached"][..]), ("Work", &["work:"][..]),
        ("Sites", &["sites-local"][..]), ("Finance", &["finance-local"][..]),
        ("Preferences", &["appearance-and-typing"][..]), ("Personal pins", &["personal-pins"][..]),
    ] {
        let belongs = |id: &str| matches.iter().any(|key| if *key == "work:" { id.starts_with(key) } else { id == *key });
        let offered = ids.iter().filter(|id| belongs(id)).count();
        let included = ids.iter().filter(|id| belongs(id) && selected.iter().any(|s| s == **id)).count();
        let state = if offered == 0 { "Not offered in the reviewed exports".to_string() }
            else { format!("{included} of {offered} included; {} skipped or unavailable", offered - included) };
        rows.push(format!("{name} • {state}"));
    }
    rows.push("Personal pins require their own explicit selection; including another category does not include them. Categories not offered or skipped remain at the source. A selection covers only the reviewed eligible items, not every item or setting in that category.".into());
    rows.push("Spaces is not a selectable transfer. Any Spaces totals shown in the snapshot review describe source content, not content copied to the native profile. Keep the original for Spaces pages, history, rooms and connections.".into());
    rows.push("A snapshot may also inventory opaque or unsupported data. Its presence or preservation in the source does not mean it was selected, imported or can be opened in the native profile. Keep the original snapshot and profile for those domains.".into());
    rows
}

fn work_transfer_guidance() -> &'static str {
    "In Work, Review Work library export creates a chooser export of supported saved items, revisions and managed files. Optional exports can include owned text, PNG/JPEG, and, in the separate v4 review, eligible static WebP inputs. Image copies retain their original bytes and may contain sensitive embedded metadata. Only selected, reviewed items and inputs transfer; unsaved edits, provider sessions and external workspaces stay behind. Older readers may not accept v3 or v4 snapshots. As a per-item fallback, use Save portable Work project or Save project with version history, then Import Work project in the destination. Project files are not chooser snapshots; keep the originals and review each import."
}

fn rollback_guidance() -> &'static str {
    "If the transfer stops unexpectedly, keep the destination folder and receipts intact. Select the destination profile in MuseBench and choose “Review and roll back a previous native migration”. Review the proposed removals before confirming. Rollback can be unavailable if destination files or receipts changed or cannot be verified; keep them intact and use a separate empty profile for another transfer."
}

pub(super) fn summary(choices: &[LocalMigrationChoice], selected: &[String]) -> String {
    let has = |key: &str| selected.iter().any(|id| id == key);
    let mut rows = vec![format!("Selected stores and items • {} of {}", selected.len(), choices.len())];
    for item in choices.iter().filter(|c| has(&c.id)) { rows.push(format!("Include • {}",label(item))); }
    if selected.len() < choices.len() {
        rows.push(format!("\nLeft out of this transfer • {}", choices.len() - selected.len()));
        for item in choices.iter().filter(|c| !has(&c.id)) { rows.push(format!("Skip • {}",label(item))); }
    }
    rows.extend(category_coverage(&choices.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), selected));
    rows.push(work_transfer_guidance().into());
    rows.push("\nAfter migration".into());
    if has("code-detached") {
        rows.push("Code chats and drafts open in detached folders. Reconnect your repositories, review recovered files and grant access again.".into());
        rows.push(if has("code-schedule-templates") {
            "Schedule templates start paused. Review their folders and times before enabling."
        } else { "No schedules will be copied." }.into());
    }
    if selected.iter().any(|s| s.starts_with("work:")) {
        rows.push("Work copies exported revisions and managed assets. Relink external media. Jobs, provider sessions and the original project chats stay behind.".into());
    }
    if has("finance-local") {
        rows.push("Finance keeps local imports and included statements disconnected. Link accounts again to refresh them.".into());
    }
    if has("sites-local") {
        rows.push("Sites keeps local files and any included, validated launch preferences as local plans. A stale version selection may be cleared. Review each site's planned audience, custom domain, discoverability and version. Reconnect hosting before publishing.".into());
    }
    if has("personal-pins") {
        rows.push("Personal pins keep their original account identifiers and appear for matching accounts. Sign-in, remote provider data and chats are not transferred with the pins.".into());
    }
    if has("appearance-and-typing") {
        rows.push("Only the reviewed local preferences transfer. Other browser and app settings stay with the source.".into());
    }
    rows.push("Keep the original profile for Spaces history, provider jobs, unselected data and external worktrees. Sign in again for Personal, billing and connected services. Pair devices and review tool permissions again. App control creates a new connection when enabled.".into());
    rows.push(format!("\n{}",rollback_guidance()));
    rows.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn schedule_review_follows_code_even_when_export_lists_it_first() {
        assert_eq!(review_order(["code-schedule-templates", "work:a", "code-detached"]), vec![1, 2, 0]);
        assert_eq!(review_order(["code-detached", "code-schedule-templates"]), vec![0, 1]);
        assert!(review_order([]).is_empty());
    }
    #[test]
    fn summary_reports_selected_skipped_and_unoffered_categories() {
        let choices = vec!["code-detached", "work:one", "work:two", "personal-pins"];
        let text = category_coverage(&choices, &["work:one".into(), "personal-pins".into()]).join("\n");
        assert!(text.contains("Code • 0 of 1 included"));
        assert!(text.contains("Work • 1 of 2 included"));
        assert!(text.contains("Personal pins • 1 of 1 included"));
        assert!(text.contains("Sites • Not offered"));
        assert!(text.contains("Personal pins require their own explicit selection"));
    }
    #[test]
    fn summary_distinguishes_skipped_pins() {
        let choices = vec!["personal-pins", "finance-local"];
        let text = category_coverage(&choices, &["finance-local".into()]).join("\n");
        assert!(text.contains("Personal pins • 0 of 1 included"));
        assert!(text.contains("Finance • 1 of 1 included"));
    }
    #[::core::prelude::v1::test]
    fn coverage_distinguishes_source_inventory_from_transfer() {
        let text = category_coverage(&["code-detached"], &["code-detached".into()]).join("\n");
        assert!(text.contains("Spaces is not a selectable transfer"));
        assert!(text.contains("source content, not content copied"));
        assert!(text.contains("does not mean it was selected, imported or can be opened"));
    }
    #[::core::prelude::v1::test]
    fn migration_guidance_discloses_v4_images_and_rollback_limits() {
        let work=work_transfer_guidance();
        assert!(work.contains("separate v4 review") && work.contains("static WebP"));
        assert!(work.contains("sensitive embedded metadata") && work.contains("v3 or v4"));
        let rollback=rollback_guidance();
        assert!(rollback.contains("Rollback can be unavailable"));
        assert!(rollback.contains("keep them intact") && rollback.contains("separate empty profile"));
    }
}
