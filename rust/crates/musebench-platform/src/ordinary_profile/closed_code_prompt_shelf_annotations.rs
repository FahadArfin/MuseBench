impl OrdinarySavedShelf {
    /// Browser notes only. Screenshot markup belongs to a different attachment.
    pub fn project_annotations(&self) -> Option<Vec<Value>> {
        if self.owner.is_some() || self.project_files.is_none() { return None; }
        let mut draft = json_value(self.stored.draft.as_deref()?).ok()?;
        media::annotations(&draft).ok()?;
        draft.get_mut("annotations")?.as_array_mut().map(std::mem::take)
    }
}

fn edit_project_annotation(
    db: &Connection, raw: &str, index: usize, id: &str, note: Option<&str>,
) -> Result<Option<String>> {
    let mut expected = json_value(raw)?;
    media::annotations(&expected)?;
    let notes = expected["annotations"].as_array_mut().ok_or(Stale)?;
    if notes.get(index).is_none_or(|a| a["id"] != id) { return Err(Stale); }
    if let Some(text) = note {
        if text.encode_utf16().count() > 4000 || text.contains('\0') { return Err(Unsupported); }
        notes[index]["note"] = Value::String(text.into());
    } else {
        notes.remove(index);
    }
    media::annotations(&expected)?;
    // Keep source metadata, CSS, coordinates and unrelated draft fields intact.
    let edited: String = if let Some(text) = note {
        db.query_row(
            "SELECT json_set(?1,?2,?3,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            params![raw, format!("$.annotations[{index}].note"), text], |r| r.get(0),
        )?
    } else {
        db.query_row(
            "SELECT json_set(json_remove(?1,?2),'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            params![raw, format!("$.annotations[{index}]")], |r| r.get(0),
        )?
    };
    if edited.len() > DRAFT_LIMIT as usize { return Err(Unsupported); }
    let changed = json_value(&edited)?;
    expected["updatedAt"] = changed["updatedAt"].clone();
    if changed != expected || !changed["updatedAt"].is_string() { return Err(Stale); }
    let draft = display(&edited)?;
    if draft.text.is_empty() && draft.files.is_empty() && draft.images.is_empty() && draft.annotations == 0
        && changed.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(),
            "text" | "mode" | "files" | "images" | "annotations" | "updatedAt")))
    {
        return Ok(None);
    }
    Ok(Some(edited))
}

#[cfg(test)]
mod annotation_tests {
    use super::*;

    #[test]
    fn project_annotation_change_is_bound_to_id_and_keeps_other_context() {
        let db = Connection::open_in_memory().unwrap();
        let mut value = json!({"text":"Plan the changes","mode":"plan","files":[],"images":[],
            "annotations":[{"id":"note-1","page":"https://example.invalid/review",
                "target":{"selector":"html > body > main","tag":"main","title":"","text":"Saved",
                    "rect":{"x":0,"y":0,"width":1,"height":1}},"note":"Review this."}]});
        let raw = value.to_string();
        assert!(edit_project_annotation(&db, &raw, 0, "other", None).is_err());
        assert!(edit_project_annotation(&db, &raw, 1, "note-1", None).is_err());
        for invalid in [" ", "bad\0note", &"界".repeat(4001)] {
            assert!(edit_project_annotation(&db, &raw, 0, "note-1", Some(invalid)).is_err());
        }
        let edited = edit_project_annotation(&db, &raw, 0, "note-1", Some("Review 月")).unwrap().unwrap();
        let result = json_value(&edited).unwrap();
        value["updatedAt"] = result["updatedAt"].clone();
        value["annotations"][0]["note"] = json!("Review 月");
        assert_eq!(value, result);
        let removed = edit_project_annotation(&db, &edited, 0, "note-1", None).unwrap().unwrap();
        assert_eq!(display(&removed).unwrap().annotations, 0);
        assert_eq!(display(&removed).unwrap().text, "Plan the changes");
        value["text"] = json!("");
        assert!(edit_project_annotation(&db, &value.to_string(), 0, "note-1", None).unwrap().is_none());
    }
}
