//! Project only fixed composer focus facts; never persist the raw a11y dump.
use serde_json::{json, Value};

const COMPOSER_LABEL: &str = "Code prompt, multiline with native selection and undo";

pub(super) fn summarize(raw: Option<&str>) -> Value {
    let Some(raw) = raw.filter(|raw| raw.len() <= 2 * 1024 * 1024) else {
        return Value::Null;
    };
    let Ok(tree) = serde_json::from_str::<Value>(raw) else {
        return Value::Null;
    };
    let Some(nodes) = tree.get("nodes").and_then(Value::as_object) else {
        return Value::Null;
    };
    let targets: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| {
            node.pointer("/aria/label").and_then(Value::as_str) == Some(COMPOSER_LABEL)
                && node.pointer("/aria/role").and_then(Value::as_str) == Some("MultilineTextInput")
        })
        .map(|(id, _)| id.as_str())
        .collect();
    let focus = tree.get("gpui_focus").and_then(Value::as_str);
    let active = tree.get("active_descendant_focus").and_then(Value::as_str);
    let root = tree.get("root").and_then(Value::as_str);
    // Ephemeral IDs are used only for this snapshot's equality comparisons.
    // GPUI's public dump omits AutomationId and the adapter's final focus;
    // this fixed label+role identifies a diagnostic candidate, not UIA proof.
    json!({
        "frameNumber": tree.pointer("/frame/frame_number").and_then(Value::as_u64),
        "nodeCount": nodes.len(), "composerCandidateCount": targets.len(),
        "gpuiFocusPresent": focus.is_some(),
        "gpuiFocusIsComposerCandidate": targets.len() == 1 && focus == Some(targets[0]),
        "gpuiFocusIsRoot": focus.is_some() && focus == root,
        "activeDescendantPresent": active.is_some(),
        "activeDescendantIsComposerCandidate": targets.len() == 1 && active == Some(targets[0]),
        "adapterFocusObserved": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tree(focus: Value) -> Value {
        json!({"root":"a","gpui_focus":focus,"active_descendant_focus":null,
            "frame":{"frame_number":8,"window_title":"PRIVATE"},
            "nodes":{"a":{"aria":{"role":"Window"}},"b":{"accesskit_id":"PRIVATE-ID",
                "aria":{"role":"MultilineTextInput","label":COMPOSER_LABEL,"value":"PRIVATE-TEXT"}}}})
    }
    #[test]
    fn exact_candidate_is_distinct_from_root_or_no_focus() {
        for (focus, expected, root) in [
            (json!("b"), true, false),
            (json!("a"), false, true),
            (Value::Null, false, false),
        ] {
            let output = summarize(Some(&tree(focus).to_string()));
            assert_eq!(output["gpuiFocusIsComposerCandidate"], expected);
            assert_eq!(output["gpuiFocusIsRoot"], root);
            assert_eq!(output["adapterFocusObserved"], false);
            assert!(!output.to_string().contains("PRIVATE"));
        }
    }
    #[test]
    fn duplicate_and_wrong_role_never_match() {
        let mut t = tree(json!("b"));
        t["nodes"]["c"] = t["nodes"]["b"].clone();
        assert_eq!(
            summarize(Some(&t.to_string()))["gpuiFocusIsComposerCandidate"],
            false
        );
        t["nodes"].as_object_mut().unwrap().remove("c");
        t["nodes"]["b"]["aria"]["role"] = json!("Window");
        assert_eq!(summarize(Some(&t.to_string()))["composerCandidateCount"], 0);
    }
    #[test]
    fn missing_invalid_or_oversized_snapshot_is_unavailable() {
        for value in [None, Some("{"), Some("{}")] {
            assert_eq!(summarize(value), Value::Null);
        }
        assert_eq!(
            summarize(Some(&" ".repeat(2 * 1024 * 1024 + 1))),
            Value::Null
        );
    }
}
