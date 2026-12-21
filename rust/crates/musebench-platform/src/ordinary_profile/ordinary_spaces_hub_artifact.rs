use super::{HubError, HubResult};
use musebench_core::work::{json, legacy_artifact};
use serde_json::Value;

pub(super) fn normalize(input: &Value) -> HubResult<String> {
    let bad = HubError(
        400,
        "INVALID_ARTIFACT",
        "Shared artifact content is invalid.",
    );
    let artifact = legacy_artifact::validate_artifact(input).map_err(|_| bad)?;
    json::js_stringify(&artifact).map_err(|_| bad)
}
