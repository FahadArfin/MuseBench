//! Typed model/list result from the pinned MSP 1.4.14 schema.
use serde::{Deserialize, Deserializer, Serialize};

// The protocol distinguishes missing required nullable fields from null,
// and missing optional fields from explicitly null optional values.
fn required_nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub provider_id: String,
    #[serde(deserialize_with = "required_nullable")]
    pub profile_id: Option<String>,
    // This is an open vocabulary. Unknown sources stay distinct from a provider catalog.
    pub source: String,
    pub models: Vec<CatalogEntry>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub model_id: String,
    pub display_label: String,
    pub provider_id: String,
    pub is_active: bool,
    pub is_default: bool,
    #[serde(deserialize_with = "required_nullable")]
    pub profile_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub description: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub release_date: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub context_limit: Option<i64>,
    #[serde(deserialize_with = "required_nullable")]
    pub output_limit: Option<i64>,
    #[serde(deserialize_with = "required_nullable")]
    pub cost: Option<ModelCost>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub variants: Option<Variants>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_reasoning_effort: Option<ReasoningEffort>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort_variants: Option<Vec<DescribedEffort>>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct ModelCost {
    pub input: String,
    pub output: String,
    pub cached: String,
    #[serde(deserialize_with = "required_nullable")]
    pub currency: Option<String>,
}
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultra,
}
#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct DescribedEffort {
    pub tier: ReasoningEffort,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
}
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Variants {
    Known(Vec<ReasoningEffort>),
    Unknown(UnknownVariants),
}
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UnknownVariants {
    Unknown,
}

pub const MAX_MODELS: usize = 200; // Same catalog capacity as src/shared/models.mjs.
impl ModelCatalog {
    /// Normal Code catalog projection, compatible with src/shared/models.mjs.
    /// Preserve provider order, the first matching ID and the declared effort order.
    pub fn code_projection(&self) -> Result<serde_json::Value, super::msp_handshake::Error> {
        use super::msp_handshake::Error;
        use serde_json::json;
        use std::collections::HashSet;
        if self.provider_id != "meta"
            || !matches!(
                self.source.as_str(),
                "providerCatalog" | "bundledCatalog" | "configCatalog"
            )
        {
            return Err(Error::Protocol);
        }
        let mut ids = HashSet::new();
        let mut models = Vec::new();
        for model in &self.models {
            let id = &model.model_id;
            if model.provider_id != "meta"
                || model.profile_id != self.profile_id
                || id.len() > 200
                || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
                || !ids.insert(id)
            {
                continue;
            }
            let trimmed = model
                .display_label
                .trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
            let mut label = slice_text(trimmed, 200)?;
            if label.is_empty() || label == *id {
                label = catalog_label(id).unwrap_or_else(|| id.clone());
            }
            let mut efforts = Vec::new();
            if let Some(Variants::Known(tiers)) = &model.variants {
                for tier in tiers {
                    let name = tier.name();
                    if !efforts.contains(&name) {
                        efforts.push(name);
                    }
                }
            }
            let default_effort = model
                .default_reasoning_effort
                .as_ref()
                .map(ReasoningEffort::name)
                .filter(|name| efforts.contains(name));
            models.push(json!({"id":id,"label":label,"description":slice_text(model.description.as_deref().unwrap_or(""),1200)?,
                "efforts":efforts,"defaultEffort":default_effort,"isDefault":model.is_default,
                "contextLimit":model.context_limit.filter(|n| (1..=9_007_199_254_740_991).contains(n))}));
        }
        Ok(json!({"source":self.source,"models":models}))
    }
    pub(crate) fn decode(value: serde_json::Value) -> Result<Self, super::msp_handshake::Error> {
        use super::msp_handshake::Error;
        let count = value["models"].as_array().ok_or(Error::Protocol)?.len();
        if count > MAX_MODELS {
            return Err(Error::Capacity);
        }
        serde_json::from_value(value).map_err(|_| Error::Protocol)
    }
    /// Only these bounded fields may be published in a disposable guest receipt.
    pub fn receipt_source(&self) -> &str {
        match self.source.as_str() {
            known @ ("providerCatalog" | "bundledCatalog" | "configCatalog" | "fakeCatalog"
            | "unresolvedCatalog") => known,
            _ => "other",
        }
    }
}

impl ReasoningEffort {
    fn name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
        }
    }
}

fn slice_text(value: &str, units: usize) -> Result<String, super::msp_handshake::Error> {
    let short: Vec<u16> = value.encode_utf16().take(units).collect();
    String::from_utf16(&short).map_err(|_| super::msp_handshake::Error::Protocol)
}

fn catalog_label(id: &str) -> Option<String> {
    let (name, version) = id.strip_prefix("muse-")?.split_once('-')?;
    let family = match name {
        "spark" => "Spark",
        "wonder" => "Wonder",
        _ => return None,
    };
    let (version, suffix) = version
        .strip_suffix("-contributor")
        .map_or((version, ""), |v| (v, " · Contributor"));
    let (major, minor) = version.split_once('.')?;
    if [major, minor]
        .iter()
        .any(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("Muse {family} {version}{suffix}"))
}
