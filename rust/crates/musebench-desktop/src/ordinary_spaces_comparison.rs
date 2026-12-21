//! Compare stored revisions or previously reviewed guest content after a
//! fresh membership and current page check.
use super::*;
use std::time::Duration;
include!("ordinary_spaces_work_history.rs");
include!("ordinary_spaces_guest_history.rs");

pub(super) struct Comparison {
    revision: u64,
    pub(super) guest: bool,
    prior_note: Option<(String, String)>,
    views: Vec<Vec<String>>,
    selected: usize,
    offset: usize,
}

fn content(value: &Value, state: &Value, revision: u64) -> Option<Revision> {
    let history = state["history"].as_array()?.iter().find(|r| r["revision"] == revision)?;
    if value["pageId"] != state["page"]["id"] || value["revision"] != revision
        || value["title"] != history["title"]
    {
        return None;
    }
    Revision::read(value, value.get("artifact"))
}

// Limit the number of lines and bytes handed to a single native text node.
// Preserve all text, including long single-line notes and Unicode characters.
pub(super) fn paginate(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    let mut lines = 0;
    for ch in text.chars() {
        if lines >= 30 || page.len() + ch.len_utf8() > 4096 {
            pages.push(std::mem::take(&mut page));
            lines = 0;
        }
        if ch == '\n' { lines += 1; }
        page.push(ch);
    }
    if !page.is_empty() || pages.is_empty() { pages.push(page); }
    pages
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn comparison_pages_preserve_unicode_within_byte_limit() {
    let text = format!("{}🌙\n{}", "a".repeat(4095), "é".repeat(3000));
    let pages = paginate(&text);
    assert!(pages.iter().all(|page| page.len() <= 4096));
    assert_eq!(pages.concat(), text);
    assert_eq!(paginate(""), vec![String::new()]);
}

impl Comparison {
    pub(super) fn receive(mut reply: Value, before: Option<&Value>) -> Result<(Value, Self), HostError> {
        let error = || HostError::Rejected;
        let before = before.ok_or_else(error)?;
        let view = reply["view"].take();
        let mut expected = before.clone();
        expected["serial"] = json!(before["serial"].as_u64().and_then(|s| s.checked_add(1)).ok_or_else(error)?);
        let prior = &reply["comparison"]["prior"];
        let current = &reply["comparison"]["current"];
        let head = view["page"]["revision"].as_u64().ok_or_else(error)?;
        let revision = prior["revision"].as_u64().filter(|&r| r > 0 && r < head).ok_or_else(error)?;
        if view != expected || view["snapshot"]["self"]["role"] != "owner"
            || view["conflict"] != false || view["page"]["type"] != current["type"]
            || view["page"]["body"] != current["body"]
        {
            return Err(error());
        }
        let old = content(prior, &view, revision).ok_or_else(error)?;
        let new = content(current, &view, head).ok_or_else(error)?;
        Ok((view, Self::from_revisions(revision, &old, &new, false).ok_or_else(error)?))
    }

    fn from_revisions(revision: u64, old: &Revision, new: &Revision, guest: bool) -> Option<Self> {
        fn changes(a: &str, b: &str) -> String {
            if a == b { return "The title and content are unchanged.".to_owned(); }
            let diff = similar::TextDiff::configure().timeout(Duration::from_millis(45)).diff_lines(a, b);
            diff.unified_diff().context_radius(2).to_string()
        }
        let (before, source) = old.render()?;
        let (after, current) = new.render()?;
        let summary = if before == after && source != current {
            "The displayed text is unchanged. Open Work field changes to see the saved differences.".to_owned()
        } else { changes(&before, &after) };
        let mut views = vec![paginate(&summary), paginate(&before), paginate(&after)];
        if old.work || new.work { views.push(paginate(&changes(&source, &current))); }
        let prior_note = (!old.work && old.title.encode_utf16().count() <= 160
            && old.body.encode_utf16().count() <= 100_000)
            .then(|| (old.title.clone(), old.body.clone()));
        Some(Self { revision, guest, prior_note, views, selected: 0, offset: 0 })
    }
}

fn can_start_copy(ui: &SpacesUi, state: &Value, revision: u64, head: u64, cx: &App) -> bool {
    // Only a verified body from the active comparison can seed a draft.
    ui.comparison.as_ref().is_some_and(|c| c.revision == revision && c.prior_note.is_some()
        && c.guest == guest_view(state) && (!c.guest || ui.guest_history.has(state, revision)))
        && ui.show_history && revision < head && state["page"]["revision"] == head
        && state["history"].as_array().is_some_and(|entries| entries.iter().any(|r| r["revision"] == revision))
        && matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))
        && state["snapshot"]["pages"].as_array().is_some_and(|pages| pages.len() < 100)
        && ui.draft_summary(state, None, cx).is_none()
}

pub(super) trait SpacesComparison: SpacesScreen {
    fn comparison_controls(
        &self,
        mut panel: Stateful<Div>,
        page: &str,
        serial: u64,
        head: u64,
        revision: u64,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ui = self.spaces_ui();
        let guest = ui.state.as_ref().is_some_and(guest_view);
        let artifact = ui.state.as_ref().is_some_and(|s| s["page"]["type"] == "artifact");
        let fetch = ui.state.as_ref().is_some_and(can_read_revision);
        if guest && !fetch && !ui.state.as_ref().is_some_and(|state| ui.guest_history.has(state, revision)) {
            return panel.child("This host or role provides summaries only for revisions you haven’t viewed.");
        }
        let source_page = page.to_owned();
        let page = page.to_owned();
        let active = ui.comparison.as_ref().filter(|c| c.revision == revision);
        let showing = active.is_some();
        let label = if showing { "Close comparison".into() } else if fetch {
            format!("Read revision {revision} from host and compare with {head}")
        } else if guest {
            format!("Compare previously viewed revision {revision} with {head}")
        } else {
            format!("Compare revision {revision} with {head}")
        };
        panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.compare.{revision}")))
            .label(label)
            .on_activate(!showing && blocked, cx.listener(move |this, _, w, cx| {
                if showing {
                    this.spaces_ui_mut().comparison = None;
                } else if this.spaces_ui().can_review_page(&page, serial, w, cx) {
                    if fetch {
                        this.start_spaces(json!({"operation":"readRevision","serial":serial,
                            "pageId":page,"expectedRevision":head,"revision":revision}),
                            Purpose::ReadRevision {revision, head});
                    } else if guest {
                        let request = if artifact {
                            json!({"operation":"readArtifact","serial":serial,"pageId":page,"expectedRevision":head})
                        } else {
                            json!({"operation":"refresh","serial":serial})
                        };
                        this.start_spaces(request, Purpose::CompareGuest {revision, head, artifact});
                    } else {
                        this.start_spaces(json!({"operation":"compareRevision","serial":serial,
                            "pageId":page,"expectedRevision":head,"revision":revision}), Purpose::Compare);
                    }
                }
                cx.notify();
            })));
        let Some(active) = active else { return panel; };
        if active.guest && fetch {
            panel = panel.child(format!("The host confirmed revision {revision} and current revision {head}."));
        } else if active.guest {
            panel = panel.child(format!("Revision {revision} was read in this window. Revision {head} was checked with the host."));
        }
        if let Some(state) = ui.state.as_ref().filter(|s|
            active.prior_note.is_some() && matches!(s["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))) {
            if ui.draft_summary(state, None, cx).is_some() {
                panel = panel.child("Save or discard your existing new-page draft before starting another.");
            } else if state["snapshot"]["pages"].as_array().is_some_and(|pages| pages.len() >= 100) {
                panel = panel.child("This space already has 100 pages.");
            } else {
                let disabled = blocked || !can_start_copy(ui, state, revision, head, cx);
                panel = panel.child(Button::new("ordinary.spaces.history.copy-note")
                    .label(format!("Start a new note draft from revision {revision}"))
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        if this.spaces_blocked() { return; }
                        let ui = this.spaces_ui_mut();
                        if !ui.can_review_page(&source_page, serial, w, cx)
                            || !ui.state.as_ref().is_some_and(|s| can_start_copy(ui, s, revision, head, cx))
                        { return; }
                        let Some((title, body)) = ui.comparison.as_ref().and_then(|c| c.prior_note.clone())
                        else { return; };
                        ui.begin_new_note(w, cx);
                        // Parking the active draft may fail, including on a
                        // capacity limit. Never replace an existing editor.
                        if ui.new_note && ui.state.as_ref().is_some_and(|s| s["page"].is_null()) && !ui.note_dirty(cx) {
                            ui.title.update(cx, |input,cx| input.set_value(title,w,cx));
                            ui.body.update(cx, |input,cx| input.set_value(body,w,cx));
                            ui.message = format!("Revision {revision} copied to a private draft. Create the page to share it. The original page is unchanged.");
                        }
                        cx.notify();
                    })));
            }
        }
        let labels = ["Changes".to_owned(), format!("Revision {revision}"), format!("Current revision {head}"),
            "Work field changes".to_owned()];
        for (position, name) in labels.iter().take(active.views.len()).enumerate() {
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.compare.view.{position}")))
                .label(name.clone())
                .on_activate(position == active.selected, cx.listener(move |this, _, _, cx| {
                    if let Some(c) = this.spaces_ui_mut().comparison.as_mut() {
                        c.selected = position;
                        c.offset = 0;
                    }
                    cx.notify();
                })));
        }
        if matches!(active.selected, 0 | 3) {
            panel = panel.child(format!("− Removed since revision {revision}    + Added in revision {head}"));
        }
        let pages = &active.views[active.selected];
        let offset = active.offset.min(pages.len() - 1);
        let status = format!("{} · part {} of {}",labels[active.selected],offset+1,pages.len());
        panel = panel.child(div().id("ordinary.spaces.compare.status").role(Role::Status).child(status))
            .child(div().id("ordinary.spaces.compare.text").role(Role::Paragraph)
                .child(pages[offset].clone()));
        for (id, label, destination) in [
            ("ordinary.spaces.compare.previous", "Previous part", offset.checked_sub(1)),
            ("ordinary.spaces.compare.next", "Next part", (offset+1 < pages.len()).then_some(offset+1)),
        ] {
            if let Some(destination) = destination {
                panel = panel.child(Button::new(id).label(label).on_activate(false,cx.listener(move |this, _, _, cx| {
                    if let Some(c) = this.spaces_ui_mut().comparison.as_mut() {
                        c.offset = destination;
                    }
                    cx.notify();
                })));
            }
        }
        panel
    }
}
impl<T: SpacesScreen> SpacesComparison for T {}
