//! Browser notes on drafts and saved prompts remain inert controller data.
//! Validate the persisted shape without following a page, resolving a selector,
//! rewriting a stored prompt, or granting any browser or preview authority.
use super::{fail, Connection, Result, StorageError, Value};
use musebench_core::{
    chat_transcript::archive::possible_credential,
    ordinary_code_protocol::OrdinaryCodeDraftSaveParamsAnnotationsItem as Annotation,
    work::json::{js_json_utf16_len, utf16_len},
};
use serde::Deserialize;
use std::collections::BTreeSet;

// These rows are retained byte for byte. A last-key-wins JSON view alone
// cannot establish that the stored bytes contain only the reviewed fields.
pub(super) fn check_record(db: &Connection, bytes: &[u8]) -> Result<()> {
    let duplicate: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM json_tree(CAST(?1 AS TEXT))
         WHERE typeof(key)='text' GROUP BY parent,key HAVING count(*)>1)",
            [bytes],
            |r| r.get(0),
        )
        .map_err(|_| StorageError("CORRUPT"))?;
    if duplicate {
        return fail("CORRUPT");
    }
    Ok(())
}

fn plain(text: &str, max: usize) -> bool {
    utf16_len(text) <= max && !text.contains('\0') && !possible_credential(text)
}

fn tag(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn selector(text: &str) -> bool {
    let mut parts = text.split(" > ");
    if utf16_len(text) > 1024 || parts.next() != Some("html") {
        return false;
    }
    let mut depth = 0;
    for part in parts {
        depth += 1;
        if let Some((name, suffix)) = part.split_once(":nth-of-type(") {
            let Some(n) = suffix.strip_suffix(')') else {
                return false;
            };
            if !tag(name)
                || !(1..=6).contains(&n.len())
                || n.starts_with('0')
                || !n.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
        } else if !tag(part) {
            return false;
        }
    }
    (1..=15).contains(&depth)
}

// The typed protocol closes the style property set. Check the original JSON
// too, since an explicit null and a missing optional field deserialize alike.
fn styles(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.values().all(|v| {
            let Some(s) = v.as_str() else { return false };
            if s.trim().is_empty()
                || !plain(s, 200)
                || s.chars().any(|c| c.is_control() || "<>;{}".contains(c))
            {
                return false;
            }
            let compact: String = s
                .to_ascii_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            !["url(", "expression(", "javascript:", "@import"]
                .iter()
                .any(|bad| compact.contains(bad))
        })
    })
}

fn page(text: &str) -> bool {
    if !plain(text, 4000) {
        return false;
    }
    let Ok(url) = url::Url::parse(text) else {
        return false;
    };
    // The original controller persists exactly origin + pathname. Refuse
    // credentials, queries, fragments and normalized-away components.
    matches!(url.scheme(), "http" | "https")
        && text == format!("{}{}", url.origin().ascii_serialization(), url.path())
}

pub(super) fn validate(prompt: &Value) -> Result<()> {
    let Some(values) = prompt.get("annotations") else {
        return Ok(());
    };
    let rows = values
        .as_array()
        .filter(|a| a.len() <= 20)
        .ok_or(StorageError("UNSUPPORTED"))?;
    if js_json_utf16_len(values).map_err(|_| StorageError("CORRUPT"))? > 20_000 {
        return fail("UNSUPPORTED");
    }
    let mut ids = BTreeSet::new();
    for row in rows {
        let a = Annotation::deserialize(row).map_err(|_| StorageError("UNSUPPORTED"))?;
        let t = &a.target;
        let r = &t.rect;
        if a.id.is_empty()
            || !plain(&a.id, 200)
            || a.id.chars().any(char::is_control)
            || !ids.insert(a.id)
            || !page(&a.page)
            || !plain(&a.note, 4000)
            || !selector(&t.selector)
            || !tag(&t.tag)
            || t.tag.len() > 32
            || !plain(&t.title, 160)
            || !plain(&t.text, 600)
            || ![r.x, r.y, r.width, r.height]
                .iter()
                .all(|v| (0.0..=1.0).contains(v))
            || r.width == 0.0
            || r.height == 0.0
            || r.x + r.width > 1.001
            || r.y + r.height > 1.001
            || row["target"].get("styles").is_some_and(|s| !styles(s))
            || row.get("styleChanges").is_some_and(|s| !styles(s))
            || (a.note.trim().is_empty()
                && row["styleChanges"].as_object().is_none_or(|s| s.is_empty()))
        {
            return fail("UNSUPPORTED");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn note() -> Value {
        json!({
            "id":"a", "page":"http://127.0.0.1:8123/index.html",
            "target":{"selector":"html > body > p", "tag":"p", "title":"", "text":"Hello",
                "rect":{"x":0,"y":0,"width":1,"height":1}},
            "note":"", "styleChanges":{"color":"blue"}
        })
    }

    #[test]
    fn style_only_notes_and_bounded_utf16_comments_are_supported() {
        let mut a = note();
        assert!(validate(&json!({"annotations":[a]})).is_ok());
        a["note"] = json!("🧭".repeat(2000));
        assert!(validate(&json!({"annotations":[a]})).is_ok());
        a["note"] = json!("🧭".repeat(2001));
        assert!(validate(&json!({"annotations":[a]})).is_err());
        a["note"] = json!("🧭".repeat(2000));
        let rows: Vec<_> = (0..5)
            .map(|n| {
                a["id"] = json!(n.to_string());
                a.clone()
            })
            .collect();
        assert!(validate(&json!({"annotations":rows})).is_err());
    }

    #[test]
    fn refuse_ambiguous_or_private_notes_before_copying_the_stored_json() {
        let db = Connection::open_in_memory().unwrap();
        assert!(check_record(&db, br#"{"annotations":[{"note":"one","note":"two"}]}"#).is_err());
        let a = note();
        assert!(validate(&json!({"annotations":[a,a]})).is_err());
        for (pointer, value) in [
            ("/page", json!("file:///C:/example")),
            ("/page", json!("https://example.invalid/?q=private")),
            ("/page", json!("https://example.invalid/#private")),
            ("/page", json!("https://name@example.invalid/")),
            ("/target/selector", json!("html > p:nth-of-type(0)")),
            ("/target/rect/x", json!(0.5)),
            ("/target/text", json!("password=fixture_only")),
            (
                "/styleChanges/color",
                json!("URL (https://example.invalid)"),
            ),
            ("/styleChanges/color", Value::Null),
            ("/styleChanges", json!({"custom":"blue"})),
            ("/styleChanges", json!({})),
        ] {
            let mut rejected = a.clone();
            *rejected.pointer_mut(pointer).unwrap() = value;
            assert!(
                validate(&json!({"annotations":[rejected]})).is_err(),
                "{pointer}"
            );
        }
    }
}
