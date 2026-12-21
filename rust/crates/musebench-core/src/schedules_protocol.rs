//! Closed Code schedules protocol. The source controller remains the scheduler.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub const SCHEDULES_FRAME_BYTES: usize = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchedulesStatus {
    Completed,
    Denied,
    Stale,
    Unknown,
    Unavailable,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulesContext {
    pub scope_id: String,
    pub generation: String,
    pub revision: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleSpec {
    pub title: String,
    pub project_id: String,
    pub prompt: String,
    pub start_at: String,
    pub interval_minutes: u32,
    pub max_runs: u32,
    pub run_options: RunOptions,
    pub full_access: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunOptions {
    pub reasoning: String,
    pub approval: String,
    pub budget: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum ScheduleAction {
    Save {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "expectedRevision", skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
        spec: ScheduleSpec,
    },
    Enable {
        id: String,
        #[serde(rename = "expectedRevision")]
        expected_revision: u64,
        confirmed: bool,
    },
    Pause {
        id: String,
        #[serde(rename = "expectedRevision")]
        expected_revision: u64,
    },
    Remove {
        id: String,
        #[serde(rename = "expectedRevision")]
        expected_revision: u64,
    },
    Stop {
        id: String,
        #[serde(rename = "runId")]
        run_id: String,
    },
}
#[derive(Clone, Debug)]
pub enum SchedulesRequest {
    Snapshot,
    Command {
        context: SchedulesContext,
        input: Box<ScheduleAction>,
    },
    Close {
        request_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulesSnapshot {
    pub status: SchedulesStatus,
    pub scope_id: String,
    pub generation: String,
    pub revision: u64,
    pub available: bool,
    pub timezone: String,
    pub suggested_start_at: String,
    pub projects: Vec<Value>,
    pub rows: Vec<Value>,
}
impl SchedulesSnapshot {
    pub fn context(&self) -> SchedulesContext {
        SchedulesContext {
            scope_id: self.scope_id.clone(),
            generation: self.generation.clone(),
            revision: self.revision,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulesReceipt {
    pub owner_id: String,
    pub persisted: bool,
    pub dirty: bool,
    pub busy: bool,
    pub confirmed: bool,
    pub unknown: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum SchedulesReply {
    Snapshot(SchedulesSnapshot),
    Close(SchedulesReceipt),
    Outcome { status: SchedulesStatus },
}
fn text(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.encode_utf16().count() <= max
        && !value.contains(['\0', '\u{7f}'])
}
fn revision(value: u64) -> bool {
    value > 0 && value <= 9_007_199_254_740_991
}
pub fn valid_schedule_spec(value: &ScheduleSpec) -> bool {
    text(&value.title, 100)
        && text(&value.project_id, 200)
        && text(&value.prompt, 16000)
        && text(&value.start_at, 64)
        && (value.interval_minutes == 0 || (15..=43200).contains(&value.interval_minutes))
        && (1..=100).contains(&value.max_runs)
        && ["standard", "extended", "deep"].contains(&value.run_options.budget.as_str())
        && [
            "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
        ]
        .contains(&value.run_options.reasoning.as_str())
        && ["ask", "auto", "never"].contains(&value.run_options.approval.as_str())
        && value.run_options.model.as_ref().is_none_or(|m| {
            !m.is_empty()
                && m.len() <= 200
                && m.as_bytes()[0].is_ascii_alphanumeric()
                && m.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
        })
}
pub fn method_params(
    request: &SchedulesRequest,
    generation: &str,
) -> Option<(&'static str, Value)> {
    match request {
        SchedulesRequest::Snapshot => Some(("snapshot", json!({}))),
        SchedulesRequest::Close { request_id }
            if text(request_id, 200)
                && request_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
                && !request_id.contains("..") =>
        {
            Some(("close", json!({"requestId":request_id})))
        }
        SchedulesRequest::Command { context, input } => {
            if context.generation != generation
                || !text(&context.scope_id, 200)
                || !revision(context.revision)
            {
                return None;
            }
            let valid = match input.as_ref() {
                ScheduleAction::Save {
                    id,
                    expected_revision,
                    spec: value,
                } => {
                    valid_schedule_spec(value)
                        && match (id, expected_revision) {
                            (None, None) => true,
                            (Some(id), Some(r)) => text(id, 200) && revision(*r),
                            _ => false,
                        }
                }
                ScheduleAction::Enable {
                    id,
                    expected_revision,
                    confirmed,
                } => text(id, 200) && revision(*expected_revision) && *confirmed,
                ScheduleAction::Pause {
                    id,
                    expected_revision,
                }
                | ScheduleAction::Remove {
                    id,
                    expected_revision,
                } => text(id, 200) && revision(*expected_revision),
                ScheduleAction::Stop { id, run_id } => text(id, 200) && text(run_id, 200),
            };
            if !valid {
                return None;
            }
            let mut input = serde_json::to_value(input).ok()?;
            input
                .as_object_mut()?
                .insert("type".into(), json!("codeSchedule"));
            Some(("command", json!({"context":context,"input":input})))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context() -> SchedulesContext {
        SchedulesContext {
            scope_id: "controller".into(),
            generation: "g1".into(),
            revision: 1,
        }
    }
    fn spec() -> ScheduleSpec {
        ScheduleSpec {
            title: "审阅 🌙".into(),
            project_id: "p1".into(),
            prompt: "résumé 日本語".into(),
            start_at: "2026-12-01T12:00:00.000Z".into(),
            interval_minutes: 60,
            max_runs: 3,
            run_options: RunOptions {
                reasoning: "high".into(),
                approval: "ask".into(),
                budget: "standard".into(),
                model: None,
            },
            full_access: false,
        }
    }
    #[test]
    fn closed_schedule_wire_preserves_unicode_and_requires_explicit_budget_confirmation_revision() {
        let request = SchedulesRequest::Command {
            context: context(),
            input: Box::new(ScheduleAction::Save {
                id: None,
                expected_revision: None,
                spec: spec(),
            }),
        };
        let (method, p) = method_params(&request, "g1").expect("valid paused save");
        assert_eq!(method, "command");
        assert_eq!(p["input"]["type"], "codeSchedule");
        assert_eq!(p["input"]["spec"]["title"], "审阅 🌙");
        assert_eq!(p["input"]["spec"]["fullAccess"], false);
        assert!(method_params(&request, "g2").is_none());
        for (revision, confirmed) in [(0, true), (1, false)] {
            assert!(method_params(
                &SchedulesRequest::Command {
                    context: context(),
                    input: Box::new(ScheduleAction::Enable {
                        id: "x".into(),
                        expected_revision: revision,
                        confirmed
                    })
                },
                "g1"
            )
            .is_none());
        }
        let mut bad = spec();
        bad.run_options.budget.clear();
        assert!(method_params(
            &SchedulesRequest::Command {
                context: context(),
                input: Box::new(ScheduleAction::Save {
                    id: None,
                    expected_revision: None,
                    spec: bad
                })
            },
            "g1"
        )
        .is_none());
        assert!(serde_json::from_value::<ScheduleAction>(json!({"operation":"tick"})).is_err());
    }
}
