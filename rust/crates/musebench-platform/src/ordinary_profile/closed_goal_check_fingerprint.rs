use super::*;

pub(super) fn fingerprint(check: &Value) -> Result<String> {
    let log = check["log"].as_str().ok_or(Unsupported)?;
    let diagnostics = crate::ordinary_profile::SavedProjectChecks::check_diagnostics(log);
    let body = if diagnostics.is_empty() {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Exit<'a> {
            revision: &'a Value,
            exit_code: &'a Value,
        }
        serde_json::to_string(&Exit {
            revision: &check["revision"],
            exit_code: &check["exitCode"],
        })
    } else {
        serde_json::to_string(&diagnostics)
    }
    .map_err(|_| Unsupported)?;
    Ok(format!(
        "{:x}",
        Sha256::digest(
            format!("{}\n{}", check["script"].as_str().ok_or(Unsupported)?, body).as_bytes()
        )
    ))
}
