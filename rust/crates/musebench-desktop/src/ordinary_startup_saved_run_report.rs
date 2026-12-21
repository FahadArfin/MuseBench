use super::*;
include!("ordinary_prepared_receipt.rs");
#[derive(Default)]
pub(super) struct State {
    owner: Option<Selection>,
    request: Arc<()>,
    profile: Option<Arc<OrdinaryProfile>>,
    result: Option<Report>,
    read_failed: bool,
    loading: bool,
    receipt_open: bool,
}
impl State {
    // Complete only the request that still owns this panel. A stale result may
    // retire its own spinner but must not attach to another selected owner.
    fn complete(&mut self, request: &Arc<()>, owner: &Selection, current: bool,
        result: Result<Option<Report>, ()>) {
        if !Arc::ptr_eq(&self.request, request) || self.owner.as_ref() != Some(owner) { return; }
        self.loading = false;
        if !current {
            self.owner = None;
            self.result = None;
            return;
        }
        match result {
            Ok(report) => self.result = report,
            Err(()) => self.read_failed = true,
        }
    }
}
#[derive(Deserialize)]
struct Report {
    usage: Option<Usage>,
    skills: Vec<Skill>,
    prepared: Option<Prepared>,
    #[serde(rename = "hostVersion")]
    host_version: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: u64,
    reasoning_tokens: u64,
    calls: u64,
    completed_calls: u64,
    failed_calls: u64,
    cancelled_calls: u64,
    reported_runs: u64,
    total_runs: u64,
    children_included: Option<bool>,
}
#[derive(Deserialize)]
struct Skill {
    id: String,
    scope: String,
    bytes: u64,
    total: u64,
    truncated: bool,
}
fn count(n: u64) -> String {
    let raw = n.to_string();
    let mut grouped = String::with_capacity(raw.len() + raw.len() / 3);
    for (i, c) in raw.bytes().enumerate() {
        if i > 0 && (raw.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c as char);
    }
    grouped
}
impl OrdinaryStartupView {
    fn load_run_report(&mut self, target: Selection, cx: &mut Context<Self>) {
        let Some(task) = target.task_id.clone() else {
            return;
        };
        if self.selected.as_ref() != Some(&target)
            || self.saved.sidebar.active.as_ref() != Some(&target)
            || self.closing
        {
            return;
        }
        let request = Arc::new(());
        let profile = self.saved.profile.clone();
        self.run_report = State {
            owner: Some(target.clone()),
            profile: Some(profile.clone()),
            request: request.clone(),
            loading: true,
            ..Default::default()
        };
        let expected_profile = profile.clone();
        let project = target.project_id.clone();
        let job = cx.background_executor().spawn(async move {
            let value = OrdinaryWorker::read_saved_run_report(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(8),
            ).map_err(|_| ())?;
            value.map(|value| serde_json::from_value::<Report>(value).map_err(|_| ())).transpose()
        });
        cx.spawn(async move |this, cx| {
            let report = job.await;
            let _ = this.update(cx, |v, cx| {
                let current = Arc::ptr_eq(&expected_profile, &v.saved.profile)
                    && v.selected.as_ref() == Some(&target)
                    && v.saved.sidebar.active.as_ref() == Some(&target)
                    && !v.closing;
                v.run_report.complete(&request, &target, current, report);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn run_report_controls(&self, cx: &mut Context<Self>) -> Div {
        let Some(owner) = self
            .selected
            .as_ref()
            .filter(|s| s.task_id.is_some() && Some(*s) == self.saved.sidebar.active.as_ref())
            .cloned()
        else {
            return div();
        };
        let open = self.run_report.owner.as_ref() == Some(&owner)
            && self.run_report.profile.as_ref().is_some_and(|profile| Arc::ptr_eq(profile, &self.saved.profile));
        let target = owner.clone();
        let mut body = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.run.report")
                .label(if open {
                    "Close last run usage"
                } else {
                    "Last run usage"
                })
                .on_activate(
                    self.closing,
                    cx.listener(move |v, _, _, cx| {
                        if open {
                            v.run_report.owner = None;
                            v.run_report.result = None;
                            cx.notify();
                        } else {
                            v.load_run_report(target.clone(), cx);
                        }
                    }),
                ),
        );
        if !open {
            return body;
        }
        if self.run_report.loading {
            return body.child("Reading the saved run report…");
        }
        body = body.child(
            Button::new("ordinary.run.report.refresh")
                .label("Refresh run report")
                .on_activate(
                    self.closing,
                    cx.listener(move |v, _, _, cx| v.load_run_report(owner.clone(), cx)),
                ),
        );
        let Some(report) = &self.run_report.result else {
            return body.child(if self.run_report.read_failed {
                "The saved report could not be read. Try refreshing."
            } else {
                "No saved run report is available."
            });
        };
        let mut facts = Vec::new();
        if let Some(version) = report.host_version.as_deref().filter(|version|
            version.len() <= 32 && version.split('.').count() == 3
                && version.split('.').all(|part| !part.is_empty()
                    && part.bytes().all(|b| b.is_ascii_digit()))) {
            facts.push(format!("Saved execution CLI host version · {version}"));
        }
        if let Some(u) = &report.usage {
            facts.push(format!(
                "{} input tokens · {} output tokens · {} model calls",
                count(u.input_tokens),
                count(u.output_tokens),
                count(u.calls)
            ));
            facts.push(format!(
                "{} cached tokens · {} reasoning tokens",
                count(u.cached_tokens),
                count(u.reasoning_tokens)
            ));
            facts.push(format!(
                "{} completed calls · {} failed · {} cancelled",
                count(u.completed_calls),
                count(u.failed_calls),
                count(u.cancelled_calls)
            ));
            facts.push(format!(
                "Muse reported usage for {} of {} runs. {}",
                count(u.reported_runs),
                count(u.total_runs),
                match u.children_included {
                    Some(true) => "Includes child usage.",
                    Some(false) => "Excludes child usage.",
                    None => "Child inclusion varies.",
                }
            ));
            if u.reported_runs < u.total_runs {
                facts.push("Some runs did not report usage. The totals are partial.".into());
            }
        } else {
            facts.push("No native usage report for this run.".into());
        }
        if !report.skills.is_empty() {
            facts.push("Confirmed skill loads".into());
        }
        for skill in &report.skills {
            let mut text = format!(
                "{} · {} · {} of {} bytes",
                skill.id,
                skill.scope,
                count(skill.bytes),
                count(skill.total)
            );
            if skill.truncated {
                text.push_str(" · Partial load");
            }
            facts.push(text);
        }
        if let Some(prepared) = &report.prepared {
            let opened = self.run_report.receipt_open;
            body = body.child(
                Button::new("ordinary.run.report.receipt")
                    .label(if opened {
                        "Hide prepared request receipt"
                    } else {
                        "Last prepared request receipt"
                    })
                    .on_activate(
                        self.closing,
                        cx.listener(move |s, _, _, cx| {
                            s.run_report.receipt_open = !opened;
                            cx.notify();
                        }),
                    ),
            );
            if opened {
                facts.extend(prepared.display());
            }
        }
        for (i, fact) in facts.into_iter().enumerate() {
            body = body.child(
                div()
                    .id(SharedString::from(format!("ordinary.run.report.{i}")))
                    .role(Role::Group)
                    .aria_label(fact.clone())
                    .child(fact),
            );
        }
        body
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_run_report_completion_preserves_new_owner() {
    let target = Selection { project_id: "project".into(), task_id: Some("task".into()) };
    let old = Arc::new(());
    let current = Arc::new(());
    let mut state = State { owner: Some(target.clone()), request: current.clone(), loading: true, ..Default::default() };
    state.complete(&old, &target, true, Err(()));
    assert!(state.loading && !state.read_failed && state.owner.is_some());
    state.complete(&current, &target, false, Err(()));
    assert!(!state.loading && state.owner.is_none() && !state.read_failed);
    let next = Arc::new(());
    state = State { owner: Some(target.clone()), request: next.clone(), loading: true, ..Default::default() };
    state.complete(&next, &target, true, Err(()));
    assert!(!state.loading && state.owner.is_some() && state.read_failed);
    let last = Arc::new(());
    state = State { owner: Some(target.clone()), request: last.clone(), loading: true, ..Default::default() };
    state.complete(&last, &target, true, Ok(Some(Report { usage: None, skills: vec![], prepared: None, host_version: None })));
    assert!(!state.loading && state.result.is_some() && !state.read_failed);
}
