use super::*;

// Keys are scoped by an unambiguous digest of the two owner IDs. Keep values
// as strings like other renderer settings, and never rewrite unrelated slots.
fn key(owner: &str, task: &str) -> String {
    let mut h = Sha256::new();
    for part in [owner, task] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    format!("musebench.native.taskRoots.v1.{:x}", h.finalize())
}

pub(crate) fn observe(
    profile: Arc<OrdinaryProfile>, owner: &str, task: &str,
) -> Result<Option<String>, AppearanceError> {
    let raw = OrdinaryAppearanceStore::open(profile)?.load_envelope()?;
    let Some(raw) = raw else {return Ok(None)};
    let data = parse(&raw)?;
    match data.get(key(owner, task).as_str()) {
        None => Ok(None),
        Some(Value::String(value)) if value.len() <= 8192 => Ok(Some(value.clone())),
        _ => Err(AppearanceError::Invalid),
    }
}

pub(crate) fn update(
    profile: Arc<OrdinaryProfile>, owner: &str, task: &str,
    expected: Option<&str>, next: Option<&str>,
) -> Result<(), AppearanceError> {
    let mut store = OrdinaryAppearanceStore::open(profile)?;
    let raw = store.load_envelope()?;
    let mut map = match &raw {
        None => Map::new(),
        Some(bytes) => parse(bytes)?.as_object().cloned().ok_or(AppearanceError::Invalid)?,
    };
    let slot = key(owner, task);
    if map.get(&slot) != expected.map(|v| Value::String(v.into())).as_ref() {
        return Err(AppearanceError::Conflict);
    }
    match next {
        Some(value) if value.len() <= 8192 => { map.insert(slot, Value::String(value.into())); }
        None => { map.remove(&slot); }
        _ => return Err(AppearanceError::Invalid),
    }
    let bytes = serde_json::to_vec(&map).map_err(|_| AppearanceError::Invalid)?;
    store.publish_envelope(hash(&raw), &bytes)
}

#[cfg(test)]
mod task_root_slot_tests {
    #[::core::prelude::v1::test]
    fn task_root_slot_separates_owner_and_task() {
        assert_ne!(super::key("ab","c"), super::key("a","bc"));
        assert_ne!(super::key("a","b"), super::key("b","a"));
        assert_eq!(super::key("a","b"), super::key("a","b"));
    }
}
