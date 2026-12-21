//! Read-only comparison of two exact retained version metadata rows.
use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct HistoryCompare {
    owner: SourceOwner,
    first: Version,
    second: Option<Version>,
}

impl HistoryCompare {
    fn current(&self, site: &SitesUi) -> bool {
        site.local_editor && !site.unknown && site.source_owner().as_ref() == Some(&self.owner)
            && site.versions.as_ref().is_some_and(|(revision, rows)|
                revision == &self.owner.revision && rows.contains(&self.first)
                && self.second.as_ref().is_none_or(|second| second.id != self.first.id && rows.contains(second)))
    }

    pub(super) fn includes(&self, row: &Version) -> bool {
        &self.first == row || self.second.as_ref() == Some(row)
    }
}

enum CompareNavigation { ReplaceSecond, Swap, RevealAll, OpenFiles(Version) }

fn navigate<T: SitesScreen>(view: &mut T, expected: &HistoryCompare, action: CompareNavigation,
    window: &mut Window, cx: &mut Context<T>) {
    if view.site_actions_blocked() || view.preview_active() { return; }
    let site = view.site_state_mut();
    if site.busy() || site.composing(window, cx) || site.retirement.is_some() || site.comparison.is_some()
        || site.history_compare.as_ref() != Some(expected) || !expected.current(site) {
        return;
    }
    match action {
        CompareNavigation::RevealAll => {
            site.version_filter.update(cx, |field, cx| field.set_value("", window, cx));
        }
        CompareNavigation::ReplaceSecond => {
            if expected.second.is_none() { return; }
            site.history_compare = Some(HistoryCompare { owner: expected.owner.clone(), first: expected.first.clone(), second: None });
        }
        CompareNavigation::Swap => {
            let Some(second) = &expected.second else { return; };
            site.history_compare = Some(HistoryCompare { owner: expected.owner.clone(), first: second.clone(), second: Some(expected.first.clone()) });
        }
        CompareNavigation::OpenFiles(version) => {
            if !expected.includes(&version) { return; }
            let owner = expected.owner.clone();
            site.history_compare = None;
            view.start_site(json!({"operation":"compareVersion","revision":owner.revision,
                "id":owner.id,"draftHash":owner.draft_hash,"versionId":version.id,"versionHash":version.hash}),
                Purpose::CompareVersion { owner, version });
        }
    }
    cx.notify();
}

fn printable(text: &str) -> String { text.chars().flat_map(char::escape_debug).collect() }

fn heading(row: &Version) -> String {
    format!("Version {} · {}",row.number,row.label.as_deref().map(printable).unwrap_or_else(||"Unnamed".into()))
}

fn details(row: &Version, draft_hash: &str) -> Stateful<Div> {
    let mut card = div().id(SharedString::from(format!("ordinary.sites.history-compare.version.{}",row.id)))
        .role(Role::Group).flex().flex_col().gap_1().child(heading(row));
    card = card.child(row.created_at.as_deref().map(|time| format!("Saved {}",printable(time)))
        .unwrap_or_else(||"Saved time unavailable".into()));
    if let Some(count) = row.file_count {
        card = card.child(format!("{count} saved file{}",if count == 1 {""} else {"s"}));
    } else { card = card.child("Saved file count unavailable"); }
    if let Some(bytes) = row.bytes {
        card = card.child(format!("{bytes} bytes of saved files"));
    } else { card = card.child("Saved file size unavailable"); }
    card.child(if row.hash == draft_hash { "Matches the current saved draft." } else { "Differs from the current saved draft." })
}

pub(super) fn panel<T: SitesScreen>(this: &T, mut panel: Stateful<Div>, busy: bool, cx: &mut Context<T>) -> Stateful<Div> {
    let site = this.site_state();
    let Some(review) = site.history_compare.as_ref().filter(|review|review.current(site)) else { return panel; };
    let cancelled = review.clone();
    let mut area = div().id("ordinary.sites.history-compare.preview").role(Role::Group)
        .flex().flex_col().gap_2()
        .child(div().id("ordinary.sites.history-compare.heading").role(Role::Heading).child("Compare saved version details"))
        .child("This review uses saved version metadata. Unsaved editor text is excluded.");
    area = area.child(details(&review.first, &review.owner.draft_hash));
    if let Some(second) = &review.second {
        area = area.child(details(second, &review.owner.draft_hash))
            .child(if review.first.hash == second.hash {
                "Both versions reference the same saved file bundle."
            } else {
                "These versions reference different saved file bundles. Use the file comparison for a version to inspect its changes against the current saved draft."
            });
        if let (Some(first), Some(second_count)) = (review.first.file_count, second.file_count) {
            if first == second_count {
                area = area.child("Both versions record the same number of files.");
            } else {
                let (larger, fewer, difference) = if first > second_count {
                    (review.first.number, second.number, first-second_count)
                } else { (second.number, review.first.number, second_count-first) };
                area = area.child(format!("Version {larger} records {difference} more file{} than Version {fewer}.",if difference==1 {""} else {"s"}));
            }
        }
        if let (Some(first), Some(second_bytes)) = (review.first.bytes, second.bytes) {
            let difference = first.abs_diff(second_bytes);
            area = area.child(if difference == 0 { "Both versions record the same total size.".to_owned() }
                else { format!("Their recorded total sizes differ by {difference} bytes.") });
        }
    } else {
        area = area.child("Choose another retained version below to compare its saved details.");
    }
    let navigation_blocked = busy || this.preview_active();
    if let Some(second) = &review.second {
        let expected = review.clone();
        area = area.child(Button::new("ordinary.sites.history-compare.replace-second")
            .label(format!("Keep version {} and choose another", review.first.number))
            .on_activate(navigation_blocked, cx.listener(move |view, _, window, cx|
                navigate(view, &expected, CompareNavigation::ReplaceSecond, window, cx))));
        let expected = review.clone();
        area = area.child(Button::new("ordinary.sites.history-compare.swap")
            .label(format!("Use version {} as the first version", second.number))
            .on_activate(navigation_blocked, cx.listener(move |view, _, window, cx|
                navigate(view, &expected, CompareNavigation::Swap, window, cx))));
    }
    if !site.version_filter.read(cx).value().is_empty() {
        let expected = review.clone();
        area = area.child(Button::new("ordinary.sites.history-compare.reveal-all")
            .label("Show all retained versions")
            .on_activate(navigation_blocked, cx.listener(move |view, _, window, cx|
                navigate(view, &expected, CompareNavigation::RevealAll, window, cx))));
    }
    for version in std::iter::once(&review.first).chain(review.second.iter()) {
        let version = version.clone();
        let expected = review.clone();
        area = area.child(Button::new(SharedString::from(format!("ordinary.sites.history-compare.files.{}", version.id)))
            .label(format!("Compare version {} files with saved draft", version.number))
            .on_activate(navigation_blocked, cx.listener(move |view, _, window, cx|
                navigate(view, &expected, CompareNavigation::OpenFiles(version.clone()), window, cx))));
    }
    panel = panel.child(area.child(Button::new("ordinary.sites.history-compare.cancel")
        .label("Cancel version details comparison")
        .on_activate(busy,cx.listener(move |view,_,_,cx| {
            let site = view.site_state_mut();
            if site.history_compare.as_ref() == Some(&cancelled) {
                site.history_compare = None;
                cx.notify();
            }
        }))));
    panel
}

pub(super) fn controls<T: SitesScreen>(this: &T, mut panel: Stateful<Div>, index: usize,
    version: &Version, busy: bool, cx: &mut Context<T>) -> Stateful<Div> {
    let site = this.site_state();
    if !site.local_editor || site.unknown || site.retirement.is_some() || site.comparison.is_some() { return panel; }
    let Some(owner) = site.source_owner() else { return panel; };
    let Some((revision, rows)) = site.versions.as_ref() else { return panel; };
    if revision != &owner.revision || rows.len() < 2 || rows.get(index) != Some(version) { return panel; }
    let previous = site.history_compare.clone();
    if previous.as_ref().is_some_and(|review| !review.current(site) || review.second.is_some() || review.first.id == version.id) {
        return panel;
    }
    let version = version.clone();
    let label = if previous.is_some() { format!("Compare details with version {}",version.number) }
        else { format!("Review version {} details for comparison",version.number) };
    panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.version.{index}.history-compare")))
        .label(label).on_activate(busy || this.preview_active(),cx.listener(move |view,_,w,cx| {
            if view.site_actions_blocked() || view.preview_active() { return; }
            let site = view.site_state_mut();
            if !site.local_editor || site.busy() || site.unknown || site.retirement.is_some() || site.comparison.is_some()
                || site.composing(w,cx) || site.source_owner().as_ref() != Some(&owner)
                || !site.versions.as_ref().is_some_and(|(revision, rows)| revision == &owner.revision && rows.get(index) == Some(&version))
                || site.history_compare != previous
            { return; }
            if let Some(mut review) = previous.clone().filter(|review| review.current(site) && review.second.is_none() && review.first.id != version.id) {
                review.second = Some(version.clone());
                site.history_compare = Some(review);
            } else if previous.is_none() {
                site.history_compare = Some(HistoryCompare { owner:owner.clone(), first:version.clone(), second:None });
            }
            cx.notify();
        })));
    panel
}
