use super::*;

pub(super) fn validation_profile(project: &Value) -> Result<Vec<String>> {
    if project["validationScripts"].is_null() {
        return Ok(Vec::new());
    }
    let names = project["validationScripts"].as_array().ok_or(Unsupported)?;
    if names.len() > 8 {
        return Err(Unsupported);
    }
    names
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() <= 400 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(Unsupported)
        })
        .collect()
}

// The current check shadows any older receipt, including after a failed
// rerun. Named actions never satisfy package validation, even by name.
fn receipt<'a>(task: &'a Value, script: &str) -> Option<&'a Value> {
    let matches = |r: &Value| r["action"].is_null() && r["script"] == script;
    if matches(&task["check"]) {
        return Some(&task["check"]);
    }
    task["checkReceipts"]
        .as_array()?
        .iter()
        .rev()
        .find(|r| matches(r))
}

#[derive(Default)]
pub(super) struct Report {
    revision: Option<String>,
    run: Option<(String, usize, Vec<String>, String)>,
    invalid_run: bool,
    latest: Option<(String, String, String, Option<i64>, bool)>,
    receipts: Vec<Option<(String, String)>>,
    diagnostics: Vec<diagnostics::Diagnostic>,
}

fn status(row: &Value) -> String {
    match row["status"].as_str() {
        Some(
            s @ ("passed" | "failed" | "cancelled" | "stale" | "interrupted" | "running"
            | "unknown"),
        ) => s,
        _ => "unavailable",
    }
    .to_owned()
}

fn revision(row: &Value) -> String {
    row["revision"].as_str().unwrap_or_default().to_owned()
}

impl Report {
    pub(super) fn capture(task: &Value, names: &[String]) -> Self {
        let check = &task["check"];
        let run = &task["validationRun"];
        let validation = (|| {
            let scripts = run["scripts"].as_array()?;
            let at = usize::try_from(run["index"].as_u64()?).ok()?;
            if scripts.len() > 8 || at >= scripts.len() {
                return None;
            }
            let names = scripts
                .iter()
                .map(|s| {
                    let name = s.as_str()?;
                    GoalValidationReview::valid_script_name(name).then(|| name.to_owned())
                })
                .collect::<Option<Vec<_>>>()?;
            Some((status(run), at, names, revision(run)))
        })();
        let latest = check.is_object().then(|| {
            let action = !check["action"].is_null();
            let name = check["action"]["name"]
                .as_str()
                .or_else(|| check["script"].as_str())
                .filter(|s| s.len() <= 400 && !s.chars().any(char::is_control))
                .unwrap_or("Unnamed")
                .to_owned();
            (
                name,
                status(check),
                revision(check),
                check["exitCode"].as_i64(),
                action,
            )
        });
        let receipts = names
            .iter()
            .map(|name| receipt(task, name).map(|r| (status(r), revision(r))))
            .collect();
        let diagnostics =
            SavedProjectChecks::check_diagnostics(check["log"].as_str().unwrap_or_default());
        Self {
            revision: task["revision"].as_str().map(str::to_owned),
            invalid_run: !run.is_null() && validation.is_none(),
            run: validation,
            latest,
            receipts,
            diagnostics,
        }
    }
}

#[cfg(test)]
#[test]
fn malformed_validation_is_distinct_from_absent_history() {
    let absent = Report::capture(&serde_json::json!({}), &[]);
    assert!(!absent.invalid_run);
    let malformed = Report::capture(&serde_json::json!({"validationRun":{"scripts":["test"],"index":9}}), &[]);
    assert!(malformed.invalid_run);
    assert!(malformed.run.is_none());
}

impl SavedProjectChecks {
    pub(crate) fn check_diagnostics(log: &str) -> Vec<diagnostics::Diagnostic> {
        diagnostics::parse(log)
    }

    pub(crate) fn missing_validation(
        task: &Value,
        project: &Value,
        revision: &str,
    ) -> Result<Vec<String>> {
        let names = validation_profile(project)?;
        if names.is_empty() {
            return Ok(Vec::new());
        }
        if names.iter().collect::<BTreeSet<_>>().len() != names.len()
            || names
                .iter()
                .any(|name| !GoalValidationReview::valid_script_name(name))
            || !task["checkReceipts"].is_null() && !task["checkReceipts"].is_array()
        {
            return Err(Unsupported);
        }
        Ok(names
            .into_iter()
            .filter(|name| {
                !receipt(task, name)
                    .is_some_and(|r| r["status"] == "passed" && r["revision"] == revision)
            })
            .collect())
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }

    pub fn source_changed(&self) -> bool {
        self.has_task() && self.report.revision.as_deref() != Some(self.revision())
    }

    pub fn profile_result(&self, index: usize) -> Option<(&str, bool)> {
        let (status, revision) = self.report.receipts.get(index)?.as_ref()?;
        Some((status, revision == self.revision()))
    }

    pub fn last_validation(&self) -> Option<String> {
        if self.report.invalid_run {
            return Some("Last validation · Saved validation record is unavailable or invalid.".into());
        }
        let (status, at, scripts, revision) = self.report.run.as_ref()?;
        let profile = if scripts.as_slice() == self.validation() {
            ""
        } else {
            " · Earlier profile"
        };
        let source = if revision == self.revision() {
            ""
        } else {
            " · Different source revision"
        };
        Some(format!(
            "Last validation · {status} · Step {} of {} · {}{profile}{source}",
            *at + 1,
            scripts.len(),
            scripts.get(*at)?
        ))
    }

    pub fn latest_check(&self) -> Option<String> {
        let (name, status, revision, exit, action) = self.report.latest.as_ref()?;
        let kind = if *action {
            "Latest named action"
        } else {
            "Latest check"
        };
        let exit = exit
            .map(|code| format!(" · Exit code {code}"))
            .unwrap_or_default();
        let source = if revision == self.revision() {
            "This revision"
        } else {
            "Different source revision"
        };
        Some(format!("{kind} · {name} · {status}{exit} · {source}"))
    }

    pub fn diagnostics(&self) -> impl ExactSizeIterator<Item = String> + '_ {
        self.report.diagnostics.iter().map(|d| {
            format!(
                "{}:{}:{} · {} · {}",
                d.path, d.line, d.column, d.severity, d.message
            )
        })
    }
}
