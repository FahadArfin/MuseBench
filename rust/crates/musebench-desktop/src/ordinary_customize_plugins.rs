//! Review persisted plugin decisions without launching a CLI or any plugin.
//! A hash match alone cannot authorize an executable definition.
use super::*;
use musebench_platform::ordinary_profile::{
    PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow,
};

#[path = "ordinary_customize_plugin_view.rs"]
mod view;

const PAGE: usize = 8;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Enabled,
    Disabled,
    Attention,
}

struct Search {
    input: Entity<InputState>,
    _change: Subscription,
}

impl Search {
    fn open(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Search plugins, skills, commands and agents")
            .validate(|text, _| text.encode_utf16().count() <= 200));
        let change = cx.subscribe_in(&input, w, |view, field, event, _, cx| {
            if !matches!(event, InputEvent::Change) || view.customize.pending
                || view.customize.plugin_edits(cx)
                || view.customize.plugins.search.as_ref().is_none_or(|s| s.input.entity_id() != field.entity_id())
            { return; }
            view.customize.plugins.inventory_offset = 0;
            view.customize.plugins.details = None;
            view.customize.plugins.stamp = Arc::new(());
            view.customize.inspection = None;
            cx.notify();
        });
        input.read(cx).focus_handle(cx).focus(w, cx);
        Self { input, _change: change }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    selection: Option<Selection>,
    root: Option<String>,
    generation: String,
}
impl Target {
    fn current(view: &OrdinaryStartupView) -> Option<Self> {
        if view.closing || view.opening || view.section != Section::Appearance
            || view.customize.shown_tab() != Some("plugins")
            || view.selected != view.saved.sidebar.active
        {
            return None;
        }
        Some(Self {
            selection: view.selected.clone(),
            root: view.saved.sidebar.active_project_root.clone(),
            generation: view.saved.generation.clone(),
        })
    }

    fn inspect(
        &self,
        profile: Arc<OrdinaryProfile>,
    ) -> Result<(SavedCustomize, Option<PluginCapabilityReview>), ColdComposerError> {
        let until = Instant::now() + READ_BUDGET;
        let owner = match &self.selection {
            Some(s) => SavedCustomize::open(profile, &s.project_id, s.task_id.as_deref(), until)?,
            None => SavedCustomize::profile_only(profile, until)?,
        };
        // Static manifest counts can still be displayed if permission records
        // are malformed. Only the pinned review is accepted for a mutation.
        let review = owner.review_plugin_directory(Instant::now() + READ_BUDGET).ok();
        Ok((owner, review))
    }
}

#[derive(Clone, Copy)]
enum Decision {
    Disable,
    Revoke,
}

struct Change {
    decision: Decision,
    revision: String,
    row: PluginCapabilityRow,
}
impl Change {
    fn action(&self) -> Option<PluginCapabilityAction> {
        let stable_id = self.row.stable_id.clone();
        match self.decision {
            Decision::Disable if self.row.enabled => Some(PluginCapabilityAction::Disable { stable_id }),
            Decision::Revoke if self.row.grant_present => Some(PluginCapabilityAction::Revoke { stable_id }),
            _ => None,
        }
    }

    fn observed(&self, review: &PluginCapabilityReview) -> bool {
        if self.revision != review.revision {
            return false;
        }
        let previous = &self.row;
        let Some(after) = review.rows.iter().find(|r| r.stable_id == previous.stable_id) else {
            // Removing the only saved grant for an absent decision removes the
            // orphan row itself. An installed plugin need not be present.
            return matches!(self.decision, Decision::Revoke) && previous.definition_hash.is_none();
        };
        if after.plugin_id != previous.plugin_id || after.capability_id != previous.capability_id
            || after.kind != previous.kind || after.definition_hash != previous.definition_hash
            || after.package_hash != previous.package_hash || after.entry_hash != previous.entry_hash
            || after.grant_present
        {
            return false;
        }
        match self.decision {
            Decision::Disable => !after.enabled,
            Decision::Revoke => after.enabled == previous.enabled && after.record_hash == previous.record_hash,
        }
    }
}

#[derive(Default)]
pub(super) struct Pane {
    target: Option<Target>,
    review: Option<PluginCapabilityReview>,
    inventory_offset: usize,
    search: Option<Search>,
    filter: Filter,
    details: Option<usize>,
    capability_offset: usize,
    selected: Option<usize>,
    change: Option<Change>,
    inventory_change: Option<bool>,
    stamp: Arc<()>,
}
impl Pane {
    pub(super) fn refresh_after_decision(&mut self, review: Option<PluginCapabilityReview>) {
        self.review = review;
        self.capability_offset = 0;
        self.selected = None;
        self.change = None;
        self.inventory_change = None;
        self.stamp = Arc::new(());
    }
    pub(super) fn begin_inventory_check(&mut self) {
        if let Some(review) = self.review.as_mut() { review.discard_cli_listing(); }
        self.stamp = Arc::new(());
    }
    pub(super) fn management_review(&self) -> Option<&PluginCapabilityReview> {
        self.review.as_ref()
    }
    pub(super) fn release_management_handles(&mut self) {
        self.refresh_after_decision(None);
        self.inventory_offset = 0;
    }

    pub(super) fn accept_inventory(&mut self, review: PluginCapabilityReview) -> bool {
        if self.review.as_ref().is_none_or(|previous| previous.revision != review.revision)
            || review.cli_listing().is_none() { return false; }
        self.review = Some(review);
        self.selected = None;
        self.capability_offset = 0;
        self.stamp = Arc::new(());
        true
    }
    fn selected(&self) -> Option<&PluginCapabilityRow> {
        self.review.as_ref()?.rows.get(self.selected?)
    }
}

impl Customize {
    pub(in crate::ordinary_startup_view) fn plugin_edits(&self, _cx: &App) -> bool {
        self.plugins.change.is_some() || self.plugins.inventory_change.is_some() || self.plugin_decision.active()
            || self.manage.active()
    }
    pub(in crate::ordinary_startup_view) fn plugin_private(&self) -> bool {
        self.shown_tab() == Some("plugins") && (self.pending || self.plugins.target.is_some() || self.manage.active())
    }
}

#[derive(Clone, Copy)]
enum Control {
    Search,
    Clear,
    Filter(Filter),
    Package(usize),
    ReviewInventory(bool),
    CommitInventory,
    InventoryPage(usize),
    CapabilityPage(usize),
    Inspect(usize),
    Definition(usize),
    Propose(Decision),
    Close,
    Commit,
}

enum Edit {
    Capability(Change, PluginCapabilityAction),
    Inventory(bool),
}

impl OrdinaryStartupView {
    pub(super) fn inspect_plugin_settings(&mut self, cx: &mut Context<Self>) {
        let Some(target) = Target::current(self) else { return };
        if self.busy() || self.customize.plugin_edits(cx) { return; }
        self.plugin_job(target, None, cx);
    }

    fn plugin_control(
        &mut self,
        stamp: &Arc<()>,
        action: Control,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.customize.plugin_decision.active() || self.customize.manage.active()
            || !Arc::ptr_eq(stamp, &self.customize.plugins.stamp)
            || self.customize.shown_tab() != Some("plugins")
        {
            return;
        }
        if matches!(action, Control::Close) {
            // The permission snapshot pins package handles. Release it when
            // the user dismisses the inspection, even after a selection change.
            self.customize.plugins = Default::default();
            self.customize.inspection = None;
            self.customize.owner = None;
            self.customize.notice.clear();
            cx.notify();
            return;
        }
        let Some(target) = Target::current(self) else { return };
        let state = &mut self.customize;
        let Some((selection, owner)) = &state.owner else { return };
        let pane = &mut state.plugins;
        if pane.target.as_ref() != Some(&target) || selection != &target.selection {
            return;
        }
        match action {
            Control::CommitInventory => {
                let Some(allow) = pane.inventory_change else { return };
                if !w.is_window_active() || !w.is_visible() || shortcuts::native_composition() { return; }
                if allow && pane.review.as_ref().and_then(|r| r.cli_listing()).is_none() {
                    pane.inventory_change = None;
                    pane.stamp = Arc::new(());
                    state.notice = "The comparison expired. Compare the inventory with Muse CLI again.".into();
                    cx.notify();
                    return;
                }
                let Some(review) = pane.review.take() else { return };
                let Some((_, owner)) = state.owner.take() else { return };
                self.plugin_job(target, Some((owner, review, Edit::Inventory(allow))), cx);
                return;
            }
            _ if pane.inventory_change.is_some() => return,
            Control::Commit => {
                if !w.is_window_active() || !w.is_visible() || shortcuts::native_composition() {
                    state.notice = "Return to this window and finish composing text before confirming.".into();
                    cx.notify();
                    return;
                }
                let Some(change) = pane.change.as_ref() else { return };
                if pane.selected() != Some(&change.row)
                    || !pane.review.as_ref().is_some_and(|r| r.revision == change.revision)
                {
                    pane.change = None;
                    pane.stamp = Arc::new(());
                    state.notice = "The inspected capability changed. Review it again.".into();
                    cx.notify();
                    return;
                }
                let Some(action) = change.action() else { return };
                let Some(change) = pane.change.take() else { return };
                let Some(review) = pane.review.take() else { return };
                let Some((_, owner)) = state.owner.take() else { return };
                self.plugin_job(target, Some((owner, review, Edit::Capability(change, action))), cx);
                return;
            }
            _ if pane.change.is_some() => return,
            Control::ReviewInventory(allow) => {
                let Some(r) = pane.review.as_ref() else { return };
                if allow == r.inventory_approved() || r.revision == "absent"
                    || (allow && (!r.inventory_eligible() || r.cli_listing().is_none())) { return; }
                pane.inventory_change = Some(allow);
                state.inspection = None;
            }
            Control::Search => {
                if pane.search.is_none() { pane.search = Some(Search::open(w, cx)); }
            }
            Control::Clear => {
                pane.search = None;
                pane.filter = Filter::All;
                pane.details = None;
                pane.inventory_offset = 0;
                state.inspection = None;
            }
            Control::Filter(filter) => {
                pane.filter = filter;
                pane.details = None;
                pane.inventory_offset = 0;
                state.inspection = None;
            }
            Control::Package(index) => {
                if !owner.plugins.as_ref().is_some_and(|list| index < list.len()) { return; }
                pane.details = (pane.details != Some(index)).then_some(index);
            }
            Control::InventoryPage(offset) => {
                if !owner.plugins.as_ref().is_some_and(|items| offset < items.len()) { return; }
                pane.inventory_offset = offset;
                pane.details = None;
                state.inspection = None;
            }
            Control::CapabilityPage(offset) => {
                if !pane.review.as_ref().is_some_and(|review| offset < review.rows.len()) { return; }
                pane.capability_offset = offset;
                pane.selected = None;
            }
            Control::Inspect(index) => {
                if !pane.review.as_ref().is_some_and(|review| index < review.rows.len()) { return; }
                pane.selected = (pane.selected != Some(index)).then_some(index);
            }
            Control::Definition(index) => {
                if pane.selected != Some(index) || !w.is_visible() || !w.is_window_active() { return; }
                let Some(id) = pane.selected().filter(|r| r.installed).map(|r| r.plugin_id.clone()) else { return };
                let Some(items) = owner.plugins.as_ref() else { return };
                let Some(index) = items.iter().position(|r| r.id == id) else { return };
                // The directory groups enabled packages ahead of disabled ones.
                // Resolve the corresponding unfiltered page before inspecting.
                let enabled_before = items[..index].iter().filter(|r| r.enabled).count();
                let position = if items[index].enabled { enabled_before } else {
                    items.iter().filter(|r| r.enabled).count() + index - enabled_before
                };
                pane.search = None;
                pane.filter = Filter::All;
                pane.details = None;
                pane.inventory_offset = position / PAGE * PAGE;
                pane.stamp = Arc::new(());
                self.inspect_plugin_with_cli(Some(id), w, cx);
                return;
            }
            Control::Propose(decision) => {
                let Some(row) = pane.selected() else { return };
                let Some(review) = &pane.review else { return };
                let change = Change { decision, revision: review.revision.clone(), row: row.clone() };
                if change.action().is_none() { return; }
                pane.change = Some(change);
                state.inspection = None;
            }
            Control::Close => return,
        }
        pane.stamp = Arc::new(());
        state.notice.clear();
        cx.notify();
    }

    fn plugin_job(
        &mut self,
        target: Target,
        write: Option<(SavedCustomize, PluginCapabilityReview, Edit)>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.customize;
        if state.pending { return; }
        let Some(attempt) = state.attempt.checked_add(1) else { return; };
        state.attempt = attempt;
        state.pending = true;
        state.confirm = false;
        state.owner = None;
        state.inspection = None;
        state.plugins = Pane { target: Some(target.clone()), ..Default::default() };
        let writing = write.is_some();
        state.notice = if writing {
            "Applying the reviewed plugin access change…"
        } else {
            "Reading installed plugin records and saved access decisions…"
        }.into();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let request = target.clone();
        let job = cx.background_executor().spawn(async move {
            let mut inventory = None;
            let change = if let Some((mut owner, review, edit)) = write {
                match edit {
                    Edit::Capability(change, action) => {
                        owner.change_plugin_capability(review, action, Instant::now() + READ_BUDGET)?;
                        Some(change)
                    }
                    Edit::Inventory(allow) => {
                        inventory = Some((allow, review.revision.clone()));
                        owner.change_inventory_review(review, allow, Instant::now() + READ_BUDGET)?;
                        None
                    }
                }
            } else {
                None
            };
            let (owner, review) = request.inspect(profile)?;
            Ok::<_, ColdComposerError>((owner, review, change, inventory))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |view, cx| {
                if !std::sync::Arc::ptr_eq(&expected_profile, &view.saved.profile)
                    || view.customize.attempt != attempt || !view.customize.pending { return; }
                view.customize.pending = false;
                cx.notify();
                if Target::current(view).as_ref() != Some(&target) {
                    view.customize.notice.clear();
                    return;
                }
                let state = &mut view.customize;
                match result {
                    Ok((owner, review, change, inventory)) => {
                        state.owner = Some((target.selection, owner));
                        let pane = &mut state.plugins;
                        if let Some(change) = change {
                            let Some(current) = review.as_ref().filter(|r| change.observed(r)) else {
                                state.notice = "Could not confirm the requested state after the write. Inspect the current records before another change.".into();
                                return;
                            };
                            pane.selected = current.rows.iter().position(|r| r.stable_id == change.row.stable_id);
                            pane.capability_offset = pane.selected.unwrap_or(0) / PAGE * PAGE;
                            state.notice = match change.decision {
                                Decision::Disable => "Confirmed the disabled setting and absence of an app grant.",
                                Decision::Revoke => "Confirmed that the app grant is gone. The CLI decision was left alone.",
                            }.into();
                        } else if let Some((allow, revision)) = inventory {
                            if !review.as_ref().is_some_and(|r| r.inventory_approved() == allow && r.revision == revision) {
                                state.notice = "Could not confirm this inventory after saving. Inspect again before another change.".into();
                                return;
                            }
                            state.notice = if allow { "Confirmed this inventory review. CLI permissions are unchanged." }
                                else { "Removed the inventory review. The installed packages are unchanged." }.into();
                        } else if review.is_none() {
                            state.notice = "Could not verify saved capability decisions and grants together. Installed plugin records are read-only.".into();
                        } else {
                            state.notice.clear();
                        }
                        pane.review = review;
                        pane.stamp = Arc::new(());
                    }
                    Err(error) => {
                        state.notice = match error {
                            ColdComposerError::Unknown if writing => "The change may already be saved. Inspect the current records before retrying.",
                            _ if writing => "Could not confirm the change against the current inventory. Inspect again and review the saved state.",
                            _ => "Could not read this profile and selection. Inspect again after other workspace changes finish.",
                        }.into();
                    }
                }
            });
        }).detach();
        cx.notify();
    }
}
