use super::WorkError;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct WorkContext {
    pub now: String,
    pub ids: Vec<String>,
    pub next_id: usize,
}
impl WorkContext {
    pub fn take_id(&mut self) -> Result<String, WorkError> {
        let id = self
            .ids
            .get(self.next_id)
            .cloned()
            .ok_or_else(|| WorkError {
                name: "WorkContextError".into(),
                message: "Deterministic Work ID sequence exhausted.".into(),
                code: Some("ID_SEQUENCE_EXHAUSTED".into()),
                path: None,
            })?;
        self.next_id += 1;
        Ok(id)
    }
}
#[derive(Debug, Clone, Default)]
pub struct ValidationContext {
    pub asset_ids: Option<BTreeSet<String>>,
    pub ids: BTreeSet<String>,
    pub path: String,
}
