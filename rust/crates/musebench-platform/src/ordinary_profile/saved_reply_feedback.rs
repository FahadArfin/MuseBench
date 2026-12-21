use super::*;
use std::collections::BTreeMap;

pub struct SavedReplyFeedback;

fn original_key(task: &str, message: &str) -> Result<String, AppearanceError> {
    for id in [task, message] {
        if id.is_empty() || id.len() > 800 || id.chars().any(char::is_control) {
            return Err(AppearanceError::Invalid);
        }
    }
    Ok(format!("musebench-response-feedback:{task}:{message}"))
}

fn envelope(raw: Option<&[u8]>) -> Result<Map<String, Value>, AppearanceError> {
    match raw {
        Some(bytes) => parse(bytes)?
            .as_object()
            .cloned()
            .ok_or(AppearanceError::Invalid),
        None => Ok(Map::new()),
    }
}
fn liked(map: &Map<String, Value>, key: &str) -> Result<bool, AppearanceError> {
    match map.get(key) {
        None => Ok(false),
        Some(Value::String(value)) if value == "helpful" => Ok(true),
        _ => Err(AppearanceError::Invalid),
    }
}

// After publication, a failed read or an invalid readback cannot establish
// whether the toggle was persisted. Do not report a pre-write failure.
fn confirmed_feedback(
    raw: Result<Option<Vec<u8>>, AppearanceError>, key: &str, previous: bool,
) -> Result<bool, AppearanceError> {
    // Publication always writes an envelope, even when removing the last
    // feedback entry. A missing file cannot confirm a successful removal.
    let raw = raw.map_err(|_| AppearanceError::Unknown)?.ok_or(AppearanceError::Unknown)?;
    let map = envelope(Some(&raw)).map_err(|_| AppearanceError::Unknown)?;
    let saved = liked(&map, key).map_err(|_| AppearanceError::Unknown)?;
    if saved == previous { Err(AppearanceError::Unknown) } else { Ok(saved) }
}
impl SavedReplyFeedback {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        task: &str,
        ids: &[String],
    ) -> Result<BTreeMap<String, bool>, AppearanceError> {
        if ids.len() > 120 {
            return Err(AppearanceError::Invalid);
        }
        let raw = OrdinaryAppearanceStore::open(profile)?.load_envelope()?;
        let map = envelope(raw.as_deref())?;
        ids.iter()
            .map(|id| Ok((id.clone(), liked(&map, &original_key(task, id)?)?)))
            .collect()
    }

    pub fn set(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        id: &str,
        revision: &str,
        expected: bool,
        deadline: std::time::Instant,
    ) -> Result<bool, AppearanceError> {
        let mut store = OrdinaryAppearanceStore::open(profile.clone())?;
        let raw = store.load_envelope()?;
        let mut map = envelope(raw.as_deref())?;
        let key = original_key(task, id)?;
        if liked(&map, &key)? != expected {
            return Err(AppearanceError::Conflict);
        }
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| AppearanceError::Conflict)?;
        roots
            .verify_saved_reply(project, task, id, revision, deadline)
            .ok()
            .flatten()
            .ok_or(AppearanceError::Conflict)?;
        if expected {
            map.remove(&key);
        } else {
            map.insert(key.clone(), Value::String("helpful".into()));
        }
        let bytes = serde_json::to_vec(&map).map_err(|_| AppearanceError::Invalid)?;
        store.publish_envelope(hash(&raw), &bytes)?;
        confirmed_feedback(store.load_envelope(), &key, expected)
    }
}

#[cfg(test)]
mod feedback_readback_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn feedback_readback_only_confirms_the_requested_toggle() {
        let key = original_key("task", "message").unwrap();
        let mut map = Map::new();
        map.insert(key.clone(), Value::String("helpful".into()));
        let bytes = serde_json::to_vec(&map).unwrap();
        assert_eq!(confirmed_feedback(Ok(Some(bytes.clone())), &key, false), Ok(true));
        assert_eq!(confirmed_feedback(Ok(Some(bytes)), &key, true), Err(AppearanceError::Unknown));
        assert_eq!(confirmed_feedback(Ok(None), &key, true), Err(AppearanceError::Unknown));
        assert_eq!(confirmed_feedback(Ok(Some(b"{}".to_vec())), &key, true), Ok(false));
        assert_eq!(confirmed_feedback(Ok(Some(b"bad json".to_vec())), &key, false), Err(AppearanceError::Unknown));
        assert_eq!(confirmed_feedback(Err(AppearanceError::Unavailable), &key, false), Err(AppearanceError::Unknown));
    }
}
