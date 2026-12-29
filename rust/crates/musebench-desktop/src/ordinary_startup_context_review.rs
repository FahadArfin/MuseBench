use musebench_platform::ordinary_profile::{ColdComposerError, SavedExecReview};
use serde_json::Value as ContextSummary;

struct DraftReview {
    owner: Selection,
    generation: String,
    profile: Arc<OrdinaryProfile>,
    request: Arc<()>,
    peer: Option<Arc<musebench_platform::process::InteractiveMspSession>>,
    result: Option<Result<ContextSnapshot, ColdComposerError>>,
    page: usize,
}

fn same_context_profile<T>(reviewed:&Arc<T>,current:&Arc<T>)->bool { Arc::ptr_eq(reviewed,current) }

fn same_context_peer<T>(reviewed: Option<&Arc<T>>, current: Option<&Arc<T>>) -> bool {
    match (reviewed, current) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

struct ContextSnapshot {
    route: &'static str,
    summary: ContextSummary,
    pages: Vec<String>,
}

impl ContextSnapshot {
    fn new(route: &'static str, (prompt, summary): (String, ContextSummary)) -> Self {
        // Keep the complete assembled text, including whitespace and source JSON.
        // Split only for display so one long attachment cannot dominate layout.
        let mut text = prompt.as_str();
        let mut pages = Vec::new();
        while let Some((end, _)) = text.char_indices().nth(2400) {
            let split = text[..end].rfind('\n').filter(|&i| i > end / 2).map_or(end, |i| i + 1);
            pages.push(text[..split].to_owned());
            text = &text[split..];
        }
        pages.push(text.to_owned());
        Self { route, summary, pages }
    }
}

// Report only fields actually present in the inspected receipt. This is a
// source-list display bound, not a claim that hidden references were omitted
// from the assembled prompt.
fn context_review_notes(summary: &ContextSummary) -> Vec<String> {
    let mut notes=Vec::new();
    if summary["historyMode"] == "native" {
        notes.push("Session-internal history and provider-added context are not visible in this saved-draft preview.".into());
    } else {
        if let Some(n)=summary["truncatedMessages"].as_u64().filter(|n|*n>0) {
            notes.push(format!("{n} replayed messages were shortened in the assembled prompt."));
        }
        if let Some(n)=summary["omittedMessages"].as_u64().filter(|n|*n>0) {
            notes.push(format!("{n} saved history messages were omitted from the assembled prompt."));
        }
    }
    if let Some(rows)=summary["receipt"]["sources"].as_array() {
        let hidden=rows.len().saturating_sub(8);
        if hidden>0 {notes.push(format!("{hidden} selected file references are not shown in the source list; their inclusion in the prompt is unchanged."));}
    }
    if let Some(n)=summary["sourceAudit"]["omitted"].as_u64().filter(|n|*n>0) {
        notes.push(format!("{n} historical file references are not shown in the source list; their inclusion in the prompt is unchanged."));
    }
    notes
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn context_review_rejects_profile_replacement_even_with_matching_ids() {
    let first=Arc::new(());let replacement=Arc::new(());
    assert!(same_context_profile(&first,&first));
    assert!(!same_context_profile(&first,&replacement));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn context_review_notes_distinguish_prompt_omissions_from_display_limits() {
    let summary=serde_json::json!({"historyMode":"replay","truncatedMessages":2,"omittedMessages":3,
        "receipt":{"sources":vec![serde_json::json!({});10]},"sourceAudit":{"omitted":4}});
    let notes=context_review_notes(&summary);
    assert_eq!(notes.len(),4);
    assert!(notes[0].contains("shortened in the assembled prompt"));
    assert!(notes[1].contains("omitted from the assembled prompt"));
    assert!(notes[2].contains("2 selected file references"));
    assert!(notes[3].contains("4 historical file references"));
    let native=context_review_notes(&serde_json::json!({"historyMode":"native"}));
    assert_eq!(native.len(),1);assert!(native[0].contains("not visible"));
    assert!(context_review_notes(&serde_json::json!({})).is_empty());
}

fn duplicate_note(seen: &mut std::collections::BTreeMap<String, String>, hash: &str, name: &str) -> String {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return String::new();
    }
    if let Some(first) = seen.get(hash) {
        format!(" · Same captured text as {first}")
    } else {
        seen.insert(hash.to_owned(), name.to_owned());
        String::new()
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn context_review_open(&self) -> bool {
        self.section == Section::Code
            && self.local_cli.live.usage.review.as_ref()
                .is_some_and(|review| self.cli_target().as_ref() == Some(&review.owner)
                    && self.saved.generation == review.generation
                    && same_context_profile(&self.saved.profile,&review.profile)
                    && same_context_peer(review.peer.as_ref(), self.local_cli.history_peer().as_ref().map(|(peer, _)| peer)))
    }

    pub(in crate::ordinary_startup_view) fn clear_context_review(&mut self) {
        self.local_cli.live.usage.review = None;
    }

    fn context_review_blocked(&self) -> bool {
        self.closing || self.busy_with_cli(self.local_cli.preview_blocked())
            || self.local_cli.live.usage.review.as_ref().is_some_and(|r| r.result.is_none())
    }

    fn inspect_saved_context(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Code || self.context_review_blocked() {
            return;
        }
        let Some(owner) = self.cli_target() else { return };
        let Some(task) = owner.task_id.clone() else { return };
        let project = owner.project_id.clone();
        let connected = self.local_cli.history_peer();
        if connected.as_ref().is_some_and(|(peer, _)| {
            peer.opened().task != task || peer.opened().project != project
        }) {
            return;
        }
        let reviewed_peer = connected.as_ref().map(|(peer, _)| peer.clone());
        let profile = self.saved.profile.clone();
        let request = Arc::new(());
        self.local_cli.live.usage.review = Some(DraftReview {
            owner, generation: self.saved.generation.clone(), profile:profile.clone(), request: request.clone(), peer: reviewed_peer, result: None, page: 0,
        });
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            if let Some((peer, saved)) = connected {
                return saved.try_lock().map_err(|_| ColdComposerError::Stale)?
                    .inspect_connected_context(&peer, deadline)
                    .map(|data| ContextSnapshot::new("Connected session", data));
            }
            match SavedExecReview::inspect_saved_context(profile.clone(), &project, &task, deadline) {
                Ok(data) => Ok(ContextSnapshot::new("Restricted turn", data)),
                Err(ColdComposerError::Unsupported) => {
                    OrdinaryMspSession::inspect_offline_context(profile, &project, &task, deadline)
                        .map(|data| ContextSnapshot::new("Interactive session · Offline preview", data))
                }
                Err(error) => Err(error),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let visible = view.context_review_open();
                let entry = &mut view.local_cli.live.usage.review;
                if let Some(review) = entry.as_mut().filter(|r| Arc::ptr_eq(&request, &r.request)) {
                    if visible {
                        review.result = Some(result);
                    } else {
                        *entry = None;
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn render_context_review(
        &self, window: &mut Window, cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex_1().min_h_0().min_w_0().flex().flex_col().gap_2();
        let Some(review) = self.local_cli.live.usage.review.as_ref() else { return panel };
        if !self.context_review_open() {
            return panel.child(div().id("ordinary.context.stale").role(Role::Status).child("The selected chat or session changed. Close this review and inspect the current context again."))
                .child(Button::new("ordinary.context.stale.close").label("Close stale context review")
                    .on_activate(false, cx.listener(|view, _, _, cx| { view.clear_context_review(); cx.notify(); })));
        }
        let mut actions = div().flex().flex_wrap().items_center().gap_2()
            .child(div().id("ordinary.context.heading").role(Role::Heading)
                .aria_label("Saved draft context").font_weight(FontWeight::BOLD)
                .child("Saved draft context"))
            .child(Button::new("ordinary.context.close").label("Back to chat")
                .on_activate(false, cx.listener(|view, _, _, cx| {
                    view.clear_context_review();
                    cx.notify();
                })))
            .child(Button::new("ordinary.context.refresh").label("Refresh")
                .on_activate(self.context_review_blocked(), cx.listener(|view, _, _, cx| {
                    view.inspect_saved_context(cx);
                })));
        let dirty = if self.local_cli.live.connected() {
            self.local_cli.live.primary.dirty(cx) || self.local_cli.live.primary.composing(window, cx)
        } else {
            self.composer.preview_ready(&self.selected) && self.composer.needs_review(window, cx)
        };
        let scope = if dirty {
            "Unsaved edits are excluded. Save them in chat before reopening this review. Nothing was sent."
        } else {
            "Saved draft preview only. It is not the provider’s complete context. Refresh after changes. This review sends nothing."
        };
        let snapshot = match &review.result {
            None => return panel.child(actions).child(scope).child("Reading the saved draft and checking selected files…"),
            Some(Err(error)) => {
                let reason = match error {
                    ColdComposerError::Stale => "The chat, session or a selected file changed. Check the saved attachments and refresh.",
                    ColdComposerError::Unknown => "Resolve pending session recovery before reviewing this draft.",
                    ColdComposerError::Unsupported => "No supported saved prompt could be assembled. Save a message, check the selected files and review any included excerpts.",
                };
                return panel.child(actions).child(scope).child(reason);
            }
            Some(Ok(snapshot)) => snapshot,
        };
        let summary = &snapshot.summary;
        let receipt = &summary["receipt"];
        let page = review.page.min(snapshot.pages.len() - 1);
        let count = snapshot.pages.len();
        if count > 1 {
            for (id, label, next) in [
                ("ordinary.context.first", "First", 0),
                ("ordinary.context.previous", "Previous", page.saturating_sub(1)),
                ("ordinary.context.next", "Next", (page + 1).min(count - 1)),
                ("ordinary.context.last", "Last", count - 1),
            ] {
                if count == 2 && matches!(label, "First" | "Last") { continue; }
                let request = review.request.clone();
                actions = actions.child(Button::new(id).label(label).on_activate(
                    page == next, cx.listener(move |view, _, _, cx| {
                        let current = &mut view.local_cli.live.usage.review;
                        if let Some(row) = current.as_mut().filter(|r| Arc::ptr_eq(&request, &r.request)) {
                            row.page = next;
                            cx.notify();
                        }
                    }),
                ));
            }
        }
        actions = actions.child(format!("Prompt page {} of {count}", page + 1));
        panel = panel.child(actions).child(scope);
        let mut body = div().id(("ordinary.context.content", page)).flex_1().min_h_0()
            .min_w_0().overflow_scroll().flex().flex_col().gap_2();
        let mode = if summary["mode"] == "plan" { "Plan" } else { "Chat" };
        body = body.child(format!(
            "{} · {mode} · {} of {} UTF-16 units · About {} text tokens",
            snapshot.route, summary["characters"], summary["limit"], summary["estimatedTokens"],
        ));
        if summary["historyMode"] == "native" {
            body = body.child("The session retains its own history. Its internal context is unavailable here.");
        } else {
            body = body.child(format!(
                "Replayed history · {} messages included · {} shortened · {} omitted · {} historical files",
                summary["includedMessages"], summary["truncatedMessages"], summary["omittedMessages"],
                summary["replayedFiles"],
            ));
        }
        for (index,note) in context_review_notes(summary).into_iter().enumerate() {
            body = body.child(div().id(("ordinary.context.preview.note",index)).role(Role::Status).child(note));
        }
        if let Some(events) = summary["compactionEvents"].as_array() {
            body = body.child(div().id("ordinary.context.compactions").role(Role::Heading).child("Saved session compactions"))
                .child("These are observed events for this session. The runtime does not provide the generated summary text for this preview.");
            if events.is_empty() {
                body = body.child("No saved compaction events for this session.");
            }
            for event in events {
                let status = event["status"].as_str().unwrap_or("unknown");
                let trigger = event["trigger"].as_str().unwrap_or("unknown");
                let at = event["at"].as_str().unwrap_or("time unavailable");
                let before = event["tokensBefore"].as_u64().map_or("unknown".into(), |n| n.to_string());
                let after = event["tokensAfter"].as_u64().map_or("unknown".into(), |n| n.to_string());
                body = body.child(format!("{trigger} · {status} · {at} · tokens {before} to {after}"));
                if let Some(through) = event["summarizedThrough"].as_str() {
                    body = body.child(format!("Summarized through: {through}"));
                }
            }
        }
        let instructions = &summary["instructionSnapshot"];
        let instruction_hashes = &receipt["instructions"];
        let mut text_sources = std::collections::BTreeMap::<String, String>::new();
        body = body.child(div().id("ordinary.context.route").role(Role::Status).child(format!("Local review route: {}. This preview has not been sent and does not confirm model delivery.", snapshot.route)))
            .child(div().id("ordinary.context.instructions").role(Role::Heading).child("Reviewed app-saved memory and instructions"))
            .child("Personal memory belongs to the profile. Project instructions belong to this selected project. The prompt pages below show the assembled saved-draft preview; inclusion here does not prove provider delivery. Repository guides, skills, inherited instructions and native session contents are outside this app-settings snapshot.");
        for (key, title) in [("personal", "Personal memory"), ("project", "Project instructions")] {
            let state = instructions[key].as_str().unwrap_or("unknown");
            body = body.child(format!("{title} · {state}"));
            if let Some(hash) = instruction_hashes[key].as_str() {
                body = body.child(format!("Text SHA-256 {hash}{}", duplicate_note(&mut text_sources, hash, title)));
            }
        }
        let recent = summary["recentContext"]["sources"].as_array().map_or(0, Vec::len);
        body = body.child(format!("Staged saved conversation excerpts · {recent} source messages"));
        if let Some(digest) = summary["recentContext"]["digest"].as_str() {
            body = body.child(format!("Staged excerpt digest {digest} · selected saved-chat scope"));
        }
        let images = summary["images"].as_array().map_or(&[][..], Vec::as_slice);
        let notes = summary["annotationCount"].as_u64().unwrap_or(0);
        body = body.child(format!(
            "{} selected files · {} separate images · {notes} page annotations",
            summary["fileCount"], images.len(),
        ));
        for image in images {
            body = body.child(format!("{} · {} · {} bytes",
                image["name"].as_str().unwrap_or_default(),
                image["mime"].as_str().unwrap_or_default(), image["bytes"]));
        }
        body = body.child(div().id("ordinary.context.selected_sources").role(Role::Heading).child("Selected project file snapshots"))
            .child("These references matched their saved attachment hashes at the captured workspace revision. Refresh after edits or attachment changes.");
        if let Some(sources) = receipt["sources"].as_array() {
            for (index, source) in sources.iter().take(8).enumerate() {
                let label = format!("Selected file {}", index + 1);
                let path = source["path"].as_str().unwrap_or_default();
                let hash = source["hash"].as_str().unwrap_or_default();
                body = body.child(format!("{label} · {path} · {} UTF-16 units · SHA-256 {hash}{}",
                    source["characters"], duplicate_note(&mut text_sources, hash, &label)));
            }
        }
        if let Some(history) = summary["sourceAudit"]["history"].as_array().filter(|rows| !rows.is_empty()) {
            body = body.child(div().id("ordinary.context.history_sources").role(Role::Heading).child("Historical file snapshots in replay"))
                .child("These are saved message attachments. The comparison uses the same captured workspace revision. A differing hash marks an earlier file version. A path outside the current capture has unverified current contents.");
            for (index, source) in history.iter().take(64).enumerate() {
                let label = format!("Historical file {}", index + 1);
                let path = source["path"].as_str().unwrap_or_default();
                let hash = source["hash"].as_str().unwrap_or_default();
                let status = match source["state"].as_str() {
                    Some("matched") => "Matches current capture",
                    Some("different") => "Stale relative to current capture",
                    _ => "Current contents unverified",
                };
                body = body.child(format!("{label} · {path} · {} message, {} from latest replayed message · {status}",
                    source["role"].as_str().unwrap_or("Unknown"), source["positionFromLatest"]));
                body = body.child(format!("Saved SHA-256 {hash} · {} UTF-16 units{}",
                    source["characters"], duplicate_note(&mut text_sources, hash, &label)));
                if source["state"] == "different" {
                    if let Some(current) = source["currentHash"].as_str() {
                        body = body.child(format!("Captured current SHA-256 {current}"));
                    }
                }
            }
        }
        body = body.child("Identical text SHA-256 values mark duplicate captured content. Source scope and inclusion are unchanged.");
        body = body.child(div().font_weight(FontWeight::BOLD).child("Assembled prompt"))
            .child(div().flex_shrink_0().child(snapshot.pages[page].clone()))
            .child(format!("Prompt SHA-256 {}", receipt["promptHash"].as_str().unwrap_or_default()))
            .child(format!("Workspace revision {}", receipt["revision"].as_str().unwrap_or_default()));
        panel.child(body)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn context_review_peer_binding_rejects_replaced_or_new_session() {
    let first = Arc::new(()); let same = first.clone(); let replacement = Arc::new(());
    assert!(same_context_peer(Some(&first), Some(&same)));
    assert!(!same_context_peer(Some(&first), Some(&replacement)));
    assert!(!same_context_peer(Some(&first), None));
    assert!(!same_context_peer(None, Some(&first)));
    assert!(same_context_peer::<()>(None, None));
}
