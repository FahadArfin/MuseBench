//! Closed, native-only Settings operation shape for the inherited protocol-2 pipe.
use crate::settings::{SettingsCommand, SettingsContext, SettingsRequest, SettingsSection};
use serde_json::{json, Value};

pub const SETTINGS_FRAME_BYTES: usize = 1024 * 1024;
fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
}
fn context(value: &SettingsContext, generation: &str) -> bool {
    identity(&value.scope_id)
        && value.generation == generation
        && value.account_generation <= 9_007_199_254_740_991
        && value.expected_revision <= 9_007_199_254_740_991
}
fn command(value: &SettingsCommand) -> bool {
    match value {
        SettingsCommand::Preference { key, value } => match key.as_str() {
            "theme" => ["dark", "light", "system"].contains(&value.as_str().unwrap_or("")),
            "textSize" => ["small", "medium", "large"].contains(&value.as_str().unwrap_or("")),
            "font" => ["system", "mono"].contains(&value.as_str().unwrap_or("")),
            "transcriptWidth" => ["narrow", "wide"].contains(&value.as_str().unwrap_or("")),
            "defaultReasoning" => [
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ]
            .contains(&value.as_str().unwrap_or("")),
            "defaultApproval" => ["ask", "auto", "never"].contains(&value.as_str().unwrap_or("")),
            "reducedMotion" | "enterToSend" | "autoPreviewFiles" | "showPredictions"
            | "musePredictions" | "sidebarCollapsed" | "notifyCompletion" | "notifyAttention"
            | "notificationSound" => value.is_boolean(),
            _ => false,
        },
        SettingsCommand::Model { id, catalog_digest } => identity(id) && identity(catalog_digest),
        SettingsCommand::ServerAction {
            name,
            revision,
            catalog_digest,
            reviewed,
            ..
        } => identity(name) && identity(revision) && identity(catalog_digest) && *reviewed,
        SettingsCommand::PluginAction {
            id,
            revision,
            catalog_digest,
            reviewed,
            ..
        } => {
            identity(id)
                && revision.as_ref().is_none_or(|r| identity(r))
                && identity(catalog_digest)
                && *reviewed
        }
        SettingsCommand::SkillActivation {
            id, catalog_digest, ..
        } => identity(id) && identity(catalog_digest),
        SettingsCommand::Background { .. }
        | SettingsCommand::Notifications { .. }
        | SettingsCommand::AccountRoute { .. } => true,
    }
}
/// The returned method and params are the only Settings values admitted to the
/// actor. No caller-selected module, path, executable, or JSON credential body.
pub fn method_params(request: &SettingsRequest, generation: &str) -> Option<(&'static str, Value)> {
    match request {
        SettingsRequest::Snapshot { section } => {
            let id = match section {
                SettingsSection::Appearance => "appearance",
                SettingsSection::Runtime => "runtime",
                SettingsSection::Tools => "tools",
                SettingsSection::Integrations => "integrations",
                SettingsSection::Background => "background",
                SettingsSection::Diagnostics => "diagnostics",
            };
            Some(("snapshot", json!({"section":id})))
        }
        SettingsRequest::Command {
            context: scope,
            input,
        } if context(scope, generation) && command(input) => {
            Some(("command", json!({"context":scope,"input":input})))
        }
        SettingsRequest::Secure {
            context: scope,
            input,
        } if context(scope, generation) => {
            let value = serde_json::to_value(input).ok()?;
            if value["kind"] != "apiKey" || !identity(value["receiptId"].as_str()?) {
                return None;
            }
            Some(("secure", json!({"context":scope,"input":value})))
        }
        SettingsRequest::Close { request_id } if identity(request_id) => {
            Some(("close", json!({"requestId":request_id})))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SecureInputRequest, SettingsStatus};

    #[test]
    fn only_typed_receipts_and_source_validated_preferences_cross_wire() {
        let scope = SettingsContext {
            scope_id: "project".into(),
            generation: "host".into(),
            account_generation: 0,
            expected_revision: 2,
        };
        let secure = SettingsRequest::Secure {
            context: scope.clone(),
            input: SecureInputRequest::ApiKey {
                receipt_id: "receipt-1".into(),
            },
        };
        let (method, params) = method_params(&secure, "host").unwrap();
        assert_eq!(method, "secure");
        assert_eq!(
            params["input"],
            json!({"kind":"apiKey","receiptId":"receipt-1"})
        );
        assert!(method_params(&secure, "wrong-host").is_none());
        let invalid = SettingsRequest::Command {
            context: scope,
            input: SettingsCommand::Preference {
                key: "theme".into(),
                value: json!({"secret":"do-not-send"}),
            },
        };
        assert!(method_params(&invalid, "host").is_none());
        let _ = SettingsStatus::Unavailable;
    }
}
