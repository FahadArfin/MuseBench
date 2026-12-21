use super::super::dictation_recovery_store::parse_speech_records;
use super::*;
use std::collections::BTreeMap;

const SPEECH: &str = "musebench:dictation-recovery:v1";

pub(in super::super) struct RendererSpeech {
    key: String,
    hash: Option<[u8; 32]>,
    pub(in super::super) text: Option<String>,
}

fn records(outer: &Map<String, Value>) -> Result<BTreeMap<String, String>, AppearanceError> {
    match outer.get(SPEECH) {
        None => Ok(BTreeMap::new()),
        Some(Value::String(raw)) => {
            parse_speech_records(raw.as_bytes()).map_err(|_| AppearanceError::Invalid)
        }
        _ => Err(AppearanceError::Invalid),
    }
}

impl RendererSpeech {
    pub(in super::super) fn read(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
    ) -> Result<Self, AppearanceError> {
        let store = OrdinaryAppearanceStore::open(profile)?;
        let raw = store.load_envelope()?;
        let key = format!("{project}:{task}");
        let outer = match raw.as_deref() {
            Some(bytes) => parse(bytes)?,
            None => Value::Object(Map::new()),
        };
        let text = records(outer.as_object().ok_or(AppearanceError::Invalid)?)?.remove(&key);
        Ok(Self {
            key,
            hash: hash(&raw),
            text,
        })
    }
    pub(in super::super) fn check(
        &self,
        profile: Arc<OrdinaryProfile>,
    ) -> Result<(), AppearanceError> {
        let store = OrdinaryAppearanceStore::open(profile)?;
        if hash(&store.load_envelope()?) != self.hash {
            return Err(AppearanceError::Conflict);
        }
        Ok(())
    }
    pub(in super::super) fn replace(
        &mut self,
        profile: Arc<OrdinaryProfile>,
        next: Option<&str>,
    ) -> Result<(), AppearanceError> {
        let mut store = OrdinaryAppearanceStore::open(profile)?;
        let raw = store.load_envelope()?;
        if hash(&raw) != self.hash {
            return Err(AppearanceError::Conflict);
        }
        let mut outer = match raw.as_deref() {
            Some(bytes) => parse(bytes)?,
            None => Value::Object(Map::new()),
        };
        let outer = outer.as_object_mut().ok_or(AppearanceError::Invalid)?;
        let mut current = records(outer)?;
        if current.get(&self.key) != self.text.as_ref() {
            return Err(AppearanceError::Conflict);
        }
        if let Some(text) = next {
            current.insert(self.key.clone(), text.into());
        } else {
            current.remove(&self.key);
        }
        if current.is_empty() {
            outer.remove(SPEECH);
        } else {
            let inner = serde_json::to_string(&serde_json::json!({"version":1,"records":current}))
                .map_err(|_| AppearanceError::Invalid)?;
            parse_speech_records(inner.as_bytes()).map_err(|_| AppearanceError::Invalid)?;
            outer.insert(SPEECH.into(), Value::String(inner));
        }
        let bytes = serde_json::to_vec(outer).map_err(|_| AppearanceError::Invalid)?;
        store.publish_envelope(self.hash, &bytes)?;
        self.hash = Some(Sha256::digest(bytes).into());
        self.text = next.map(str::to_owned);
        Ok(())
    }
}
