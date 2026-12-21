use super::*;
use musebench_platform::process::OrdinaryWorker;

#[derive(Deserialize)]
struct ResultRow {
    run: String,
    call: String,
    command: String,
    output: String,
    reason: Option<String>,
    outcome: String,
    status: String,
    exit: i64,
    truncated: bool,
    offset: usize,
    length: usize,
    next: bool,
}
#[derive(Deserialize)]
struct Page {
    revision: String,
    count: usize,
    record: usize,
    page: usize,
    row: Option<ResultRow>,
}
fn decode_saved_result<T: serde::de::DeserializeOwned, E>(
    result: Result<Option<serde_json::Value>, E>,
) -> Result<Option<T>, ()> {
    result.map_err(|_| ())?.map(|value| serde_json::from_value(value).map_err(|_| ())).transpose()
}

#[cfg(test)]
mod saved_result_tests {
    use super::decode_saved_result;

    #[::core::prelude::v1::test]
    fn saved_result_distinguishes_absence_and_failure() {
        assert_eq!(decode_saved_result::<u64, ()>(Ok(None)), Ok(None));
        assert_eq!(decode_saved_result::<u64, ()>(Err(())), Err(()));
        assert_eq!(decode_saved_result::<u64, ()>(Ok(Some(serde_json::json!("bad")))), Err(()));
        assert_eq!(decode_saved_result::<u64, ()>(Ok(Some(serde_json::json!(7)))), Ok(Some(7)));
    }
}

#[derive(Default)]
pub(super) struct Pane {
    owner: Option<Selection>,
    profile: Option<Arc<OrdinaryProfile>>,
    workspace_generation: Option<String>,
    generation: u64,
    page: Option<Page>,
    failed: bool,
    missing: bool,
}
impl Pane {
    fn complete(&mut self, generation: u64, owner: &Selection, current: bool,
        result: Result<Option<Page>, ()>) {
        if self.generation != generation || self.owner.as_ref() != Some(owner) { return; }
        if !current {
            self.owner = None;
            self.profile = None;
            self.workspace_generation = None;
            self.page = None;
            return;
        }
        match result {
            Ok(Some(page)) => self.page = Some(page),
            Ok(None) => self.missing = true,
            Err(()) => self.failed = true,
        }
    }
}

impl OrdinaryStartupView {
    pub(super) fn close_saved_commands(&mut self) {
        self.saved_commands.owner = None;
        self.saved_commands.profile = None;
        self.saved_commands.workspace_generation = None;
        self.saved_commands.page = None;
        self.saved_commands.generation = self.saved_commands.generation.wrapping_add(1);
    }
    fn load_saved_commands(
        &mut self,
        owner: Selection,
        record: usize,
        page: usize,
        revision: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        if self.selected.as_ref() != Some(&owner)
            || self.saved.sidebar.active.as_ref() != Some(&owner)
        {
            return;
        }
        let profile = self.saved.profile.clone();
        let project = owner.project_id.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        self.close_saved_commands();
        let state = &mut self.saved_commands;
        state.owner = Some(owner.clone());
        state.profile = Some(expected_profile.clone());
        state.workspace_generation = Some(expected_generation.clone());
        state.failed = false;
        state.missing = false;
        let seen = state.generation;
        let job = cx.background_executor().spawn(async move {
            decode_saved_result::<Page, _>(OrdinaryWorker::read_saved_command_result(
                profile,
                &project,
                &task,
                record,
                page,
                revision.as_deref(),
                Instant::now() + Duration::from_secs(8),
            ))
        });
        cx.spawn(async move |this, cx| {
            let page = job.await;
            let _ = this.update(cx, |this, cx| {
                let current = Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    && this.saved.generation == expected_generation
                    && this.selected.as_ref() == Some(&owner)
                    && this.saved.sidebar.active.as_ref() == Some(&owner) && !this.closing;
                this.saved_commands.complete(seen, &owner, current, page);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn saved_command_controls(&self, target: &Selection, cx: &mut Context<Self>) -> Div {
        let state = &self.saved_commands;
        let owner = target.clone();
        let control_profile = self.saved.profile.clone();
        let control_generation = self.saved.generation.clone();
        let open = state.owner.as_ref() == Some(target)
            && state.profile.as_ref().is_some_and(|profile| Arc::ptr_eq(profile, &self.saved.profile))
            && state.workspace_generation.as_deref() == Some(self.saved.generation.as_str());
        let mut panel = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.commands.open")
                .label(if open {
                    "Close saved command results"
                } else {
                    "Saved command results"
                })
                .on_activate(
                    self.closing,
                    cx.listener(move |s, _, _, cx| {
                        if !Arc::ptr_eq(&control_profile, &s.saved.profile)
                            || control_generation != s.saved.generation { return; }
                        if open {
                            s.close_saved_commands();
                            cx.notify();
                        } else {
                            s.load_saved_commands(owner.clone(), 0, 0, None, cx);
                        }
                    }),
                ),
        );
        if !open {
            return panel;
        }
        if state.failed {
            return panel.child("The saved command results changed or could not be read. Close and reopen to refresh.");
        }
        if state.missing {
            return panel.child("Saved command results are unavailable for this chat.");
        }
        let Some(p) = &state.page else {
            return panel.child("Reading saved commands…");
        };
        let Some(r) = &p.row else {
            return panel.child("No command results were saved for this chat.");
        };
        let status = if r.status == "failed" || r.exit != 0 {
            "Failed"
        } else {
            "Completed"
        };
        let lines = [
            (
                "status",
                format!(
                    "PowerShell · {status} · exit {} · result {} of {}",
                    r.exit,
                    p.record + 1,
                    p.count
                ),
            ),
            ("identity", format!("Run {} · Call {}", r.run, r.call)),
            (
                "command",
                if r.command.is_empty() {
                    "No command text reported.".into()
                } else {
                    r.command.clone()
                },
            ),
            (
                "outcome",
                format!(
                    "Native outcome · {}{}",
                    r.outcome,
                    r.reason
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default()
                ),
            ),
            (
                "range",
                if r.length == 0 {
                    "No output reported.".into()
                } else {
                    format!(
                        "Output · characters {}–{} of {}",
                        r.offset + 1,
                        (r.offset + 4096).min(r.length),
                        r.length
                    )
                },
            ),
            ("output", r.output.clone()),
        ];
        for (field, line) in lines {
            if !line.is_empty() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("ordinary.commands.{field}")))
                        .role(Role::Group)
                        .aria_label(line.clone())
                        .child(line),
                );
            }
        }
        if r.truncated {
            panel = panel.child("The original command details or output were shortened.");
        }
        for (show, key, label, record, page) in [
            (
                p.page > 0,
                "previous-output",
                "Previous command output page",
                p.record,
                p.page.saturating_sub(1),
            ),
            (
                r.next,
                "next-output",
                "Next command output page",
                p.record,
                p.page + 1,
            ),
            (
                p.record > 0,
                "previous",
                "Previous command result",
                p.record.saturating_sub(1),
                0,
            ),
            (
                p.record + 1 < p.count,
                "next",
                "Next command result",
                p.record + 1,
                0,
            ),
        ] {
            if !show {
                continue;
            }
            let owner = target.clone();
            let revision = p.revision.clone();
            let profile = self.saved.profile.clone();
            let generation = self.saved.generation.clone();
            let panel_generation = state.generation;
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.commands.{key}")))
                    .label(label)
                    .on_activate(
                        self.closing,
                        cx.listener(move |s, _, _, cx| {
                            if !Arc::ptr_eq(&profile, &s.saved.profile)
                                || generation != s.saved.generation
                                || s.saved_commands.generation != panel_generation { return; }
                            s.load_saved_commands(
                                owner.clone(),
                                record,
                                page,
                                Some(revision.clone()),
                                cx,
                            )
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_commands_completion_rejects_replaced_owner() {
    let owner = Selection { project_id: "project".into(), task_id: Some("task".into()) };
    let mut pane = Pane { owner: Some(owner.clone()), generation: 2, ..Default::default() };
    pane.complete(1, &owner, true, Err(()));
    assert!(pane.owner.is_some() && !pane.failed);
    pane.complete(2, &owner, false, Ok(None));
    assert!(pane.owner.is_none() && !pane.missing);
    pane.owner = Some(owner.clone());
    pane.complete(2, &owner, true, Ok(None));
    assert!(pane.missing && !pane.failed);
}
