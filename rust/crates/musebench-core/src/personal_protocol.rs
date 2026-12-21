//! Private host/native DTOs. Never attached to a remote WebView or page IPC.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
pub const PERSONAL_FRAME_BYTES: usize = 1024 * 1024;
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentBinding {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub account_generation: u64,
    pub origin: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Opener {
    pub view_id: String,
    pub navigation_epoch: u64,
    pub origin: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum ViewOperation {
    Create {
        id: String,
        destination: String,
        partition: String,
        role: String,
        url: String,
        opener: Option<Opener>,
    },
    Catalog {
        operation: String,
        args: Vec<Value>,
        binding: DocumentBinding,
    },
    ActivatePoint {
        point: Value,
        binding: DocumentBinding,
    },
    #[serde(rename_all = "camelCase")]
    Layout {
        view_id: String,
        visible: bool,
        bounds: Option<PersonalBounds>,
    },
    #[serde(rename_all = "camelCase")]
    Focus { view_id: String },
    #[serde(rename_all = "camelCase")]
    History { view_id: String, action: String },
    #[serde(rename_all = "camelCase")]
    Flush { view_id: String },
    #[serde(rename_all = "camelCase")]
    Stop { view_id: String },
    #[serde(rename_all = "camelCase")]
    Close { view_id: String },
    #[serde(rename_all = "camelCase")]
    AccountGeneration {
        generation: String,
        account_generation: u64,
    },
}
pub fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl ViewOperation {
    pub fn method(&self) -> &'static str {
        match self {
            Self::Create { .. } => "create",
            Self::Catalog { .. } => "catalog",
            Self::ActivatePoint { .. } => "activatePoint",
            Self::Layout { .. } => "layout",
            Self::Focus { .. } => "focus",
            Self::History { .. } => "history",
            Self::Flush { .. } => "flush",
            Self::Stop { .. } => "stop",
            Self::Close { .. } => "close",
            Self::AccountGeneration { .. } => "accountGeneration",
        }
    }
    pub fn validate(&self, generation: &str) -> bool {
        let binding = |b: &DocumentBinding| {
            b.generation == generation
                && identity(&b.view_id)
                && b.navigation_epoch <= 9_007_199_254_740_991
                && b.account_generation <= 9_007_199_254_740_991
        };
        match self {
            Self::Create {
                id,
                destination,
                partition,
                role,
                url,
                opener,
            } => {
                identity(id)
                    && ["bot", "chat", "ideas", "goals"].contains(&destination.as_str())
                    && partition == "musebench-personal-muse"
                    && ["personal", "account", "metadata"].contains(&role.as_str())
                    && url.len() <= 16384
                    && (role == "account") == opener.is_some()
                    && opener.as_ref().is_none_or(|o| identity(&o.view_id))
            }
            Self::Catalog {
                operation,
                args,
                binding: b,
            } => {
                binding(b)
                    && operation.len() <= 64
                    && args.len() <= 4
                    && serde_json::to_vec(args).is_ok_and(|v| v.len() <= 8192)
            }
            Self::ActivatePoint { binding: b, point } => {
                binding(b)
                    && point.is_object()
                    && serde_json::to_vec(point).is_ok_and(|v| v.len() <= 1024)
            }
            Self::Layout {
                view_id,
                bounds,
                visible,
            } => {
                identity(view_id)
                    && (!visible || bounds.is_some())
                    && bounds.as_ref().is_none_or(|b| {
                        [b.x, b.y, b.width, b.height]
                            .iter()
                            .all(|v| v.is_finite() && v.abs() <= 100000.)
                            && b.width >= 0.
                            && b.height >= 0.
                    })
            }
            Self::History { view_id, action } => {
                identity(view_id) && ["back", "forward", "reload"].contains(&action.as_str())
            }
            Self::Focus { view_id }
            | Self::Flush { view_id }
            | Self::Stop { view_id }
            | Self::Close { view_id } => identity(view_id),
            Self::AccountGeneration {
                generation: g,
                account_generation,
            } => g == generation && *account_generation <= 9_007_199_254_740_991,
        }
    }
}
#[derive(Clone, Debug)]
pub struct FixtureOrigins(BTreeMap<String, String>);
impl FixtureOrigins {
    pub fn new(origins: BTreeMap<String, String>) -> Result<Self, &'static str> {
        let expected = [
            "https://muse.ai",
            "https://www.meta.ai",
            "https://auth.meta.com",
        ];
        if origins.len() != 3 || origins.keys().any(|k| !expected.contains(&k.as_str())) {
            return Err("Personal fixture origins denied");
        }
        let mut seen = std::collections::BTreeSet::new();
        for target in origins.values() {
            let port = target
                .strip_prefix("http://127.0.0.1:")
                .ok_or("Literal loopback required")?;
            let n = port.parse::<u16>().map_err(|_| "Invalid fixture port")?;
            if n == 0 || port != n.to_string() || !seen.insert(target.clone()) {
                return Err("Invalid fixture authority");
            }
        }
        Ok(Self(origins))
    }
    fn translate(&self, url: &str, reverse: bool) -> Option<String> {
        if url.len() > 16384 || url.bytes().any(|b| b <= 32 || b == 127 || b == b'\\') {
            return None;
        }
        self.0.iter().find_map(|(source, target)| {
            let (from, to) = if reverse {
                (target, source)
            } else {
                (source, target)
            };
            let tail = url.strip_prefix(from.as_str())?;
            if !tail.is_empty() && !tail.starts_with('/') {
                return None;
            }
            Some(format!("{to}{}", if tail.is_empty() { "/" } else { tail }))
        })
    }
    pub fn to_native(&self, url: &str) -> Option<String> {
        self.translate(url, false)
    }
    pub fn to_source(&self, url: &str) -> Option<String> {
        self.translate(url, true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_private_view_shape_rejects_script_and_url_endpoints() {
        assert!(serde_json::from_value::<ViewOperation>(
            json!({"method":"executeJavaScript","params":{"script":"evil"}})
        )
        .is_err());
        assert!(serde_json::from_value::<ViewOperation>(
            json!({"method":"focus","params":{"viewId":"personal-1","url":"evil"}})
        )
        .is_err());
        let valid:ViewOperation=serde_json::from_value(json!({"method":"catalog","params":{"operation":"auth.read","args":[],"binding":{"generation":"g","viewId":"v","navigationEpoch":1,"accountGeneration":0,"origin":"https://muse.ai"}}})).unwrap();
        assert!(valid.validate("g"));
        assert!(!valid.validate("old"));
    }
    #[test]
    fn fixture_aliases_cannot_escape_exact_loopback_authority() {
        let map = FixtureOrigins::new(BTreeMap::from([
            ("https://muse.ai".into(), "http://127.0.0.1:41001".into()),
            (
                "https://www.meta.ai".into(),
                "http://127.0.0.1:41002".into(),
            ),
            (
                "https://auth.meta.com".into(),
                "http://127.0.0.1:41003".into(),
            ),
        ]))
        .unwrap();
        assert_eq!(
            map.to_source("http://127.0.0.1:41001/thread/new").unwrap(),
            "https://muse.ai/thread/new"
        );
        for bad in [
            "http://127.0.0.1:41001@evil.invalid/",
            "http://127.0.0.1:41001.evil.invalid/",
            "http://localhost:41001/",
            "https://muse.ai/",
        ] {
            assert!(map.to_source(bad).is_none())
        }
    }
}
