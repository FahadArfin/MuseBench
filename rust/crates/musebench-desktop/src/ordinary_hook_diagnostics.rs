//! Compare validated project rows only. Never return command text or execute it.
use super::{BEFORE_FINISH, BEFORE_PROMPT, ProjectHook, event_label};

pub(super) fn describe(saved: &[ProjectHook], draft: &[ProjectHook]) -> Vec<String> {
    let count = |rows: &[ProjectHook], event: &str| {
        rows.iter()
            .filter(|h| h.enabled && h.event == event)
            .count()
    };
    let mut lines = Vec::new();
    for event in [BEFORE_PROMPT, BEFORE_FINISH] {
        lines.push(format!(
            "{} ({event}) · {} enabled at inspection → {} in draft",
            event_label(event),
            count(saved, event),
            count(draft, event)
        ));
    }
    let disabled = draft.iter().filter(|h| !h.enabled).count();
    if disabled > 0 {
        lines.push(format!(
            "Disabled in draft · {disabled} excluded from connection commands"
        ));
    }
    for (i, row) in draft.iter().enumerate() {
        if let Some(old) = saved.iter().find(|h| h.id == row.id) {
            let mut edits = Vec::new();
            if old.enabled != row.enabled {
                edits.push(if row.enabled {
                    "enabled".into()
                } else {
                    "disabled".into()
                });
            }
            if old.event != row.event {
                edits.push(format!("{} → {}", old.event, row.event));
            }
            if old.command != row.command {
                edits.push("command changed".into());
            }
            if old.timeout != row.timeout {
                edits.push(format!("timeout {} s → {} s", old.timeout, row.timeout));
            }
            if !edits.is_empty() {
                lines.push(format!("{} · {}", row.id, edits.join(", ")));
            }
        } else {
            lines.push(format!("{} · added to draft", row.id));
        }
        if row.enabled {
            if let Some(first) = draft[..i]
                .iter()
                .find(|h| h.enabled && h.event == row.event && h.command == row.command)
            {
                lines.push(format!(
                    "{} and {} specify the same enabled command for {}. Check whether both entries are intended.",
                    first.id, row.id, row.event
                ));
            }
        }
    }
    for old in saved {
        if !draft.iter().any(|h| h.id == old.id) {
            lines.push(format!("{} · removed from draft", old.id));
        }
    }
    // Compare only the shared IDs. Additions and removals are reported separately.
    let before = saved.iter().filter(|old| draft.iter().any(|row| old.id == row.id));
    let after = draft.iter().filter(|row| saved.iter().any(|old| old.id == row.id));
    if before.zip(after).any(|(old, row)| old.id != row.id) {
        lines.push("Hook order changed in the draft.".into());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, event: &str, enabled: bool) -> ProjectHook {
        ProjectHook {
            id: id.into(),
            command: "private command".into(),
            event: event.into(),
            timeout: 10,
            enabled,
        }
    }

    #[::core::prelude::v1::test]
    fn hook_diagnostics_disclose_differences_without_command_text() {
        let saved = [
            row("one", BEFORE_PROMPT, false),
            row("old", BEFORE_FINISH, true),
        ];
        let mut changed = row("one", BEFORE_FINISH, true);
        changed.command = "replacement text".into();
        changed.timeout = 30;
        let lines = describe(&saved, &[changed, row("new", BEFORE_PROMPT, false)]).join("\n");
        assert!(lines.contains(
            "one · enabled, UserPromptSubmit → Stop, command changed, timeout 10 s → 30 s"
        ));
        assert!(lines.contains("old · removed") && lines.contains("new · added"));
        assert!(!lines.contains("private command") && !lines.contains("replacement text"));
    }

    #[::core::prelude::v1::test]
    fn hook_diagnostics_only_match_enabled_duplicates_on_the_same_event() {
        let draft = [
            row("disabled", BEFORE_PROMPT, false),
            row("a", BEFORE_PROMPT, true),
            row("other", BEFORE_FINISH, true),
            row("b", BEFORE_PROMPT, true),
        ];
        let lines = describe(&draft, &draft).join("\n");
        assert!(lines.contains("2 enabled at inspection → 2 in draft"));
        assert!(lines.contains("a and b specify"));
        assert_eq!(lines.matches("same enabled command").count(), 1);
    }

    #[::core::prelude::v1::test]
    fn hook_diagnostics_distinguish_reorder_and_clear() {
        let saved = [row("a", BEFORE_PROMPT, true), row("b", BEFORE_FINISH, true)];
        let mut draft = saved.clone();
        draft.reverse();
        assert!(
            describe(&saved, &draft)
                .join("\n")
                .contains("order changed")
        );
        let removed = describe(&saved, &[]).join("\n");
        assert_eq!(removed.matches("removed from draft").count(), 2);
        assert!(!removed.contains("order changed"));
    }
}
