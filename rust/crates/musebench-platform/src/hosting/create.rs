//! Team-bound Netlify site creation. The reviewed team is re-read before the
//! single provider mutation, and the returned site must belong to that team.
use super::{http, read};
use serde_json::json;

const INVALID_NAME: &str = "Use a site name of up to 63 lowercase letters, numbers, and hyphens.";
const TEAM_CHANGED: &str =
    "The selected Netlify team changed or is unavailable. Refresh teams before creating the site.";
const UNKNOWN: &str =
    "The Netlify site creation outcome could not be verified. Refresh hosting before trying again.";

pub(super) fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    (1..=63).contains(&bytes.len())
        && alphanumeric(bytes[0])
        && alphanumeric(bytes[bytes.len() - 1])
        && bytes.iter().all(|&byte| alphanumeric(byte) || byte == b'-')
}

pub(super) fn verify_team(token: &str, team: &read::Team) -> Result<(), &'static str> {
    // GET /accounts revalidates the exact reviewed team before durable intent.
    // read.rs checks slug validity and rejects ambiguous team identifiers.
    if !valid_name(&team.slug) || (!token.is_empty() && team.slug.contains(token)) {
        return Err(TEAM_CHANGED);
    }
    let current = read::teams(token)?;
    if !current.iter().any(|entry| entry == team) {
        return Err(TEAM_CHANGED);
    }
    Ok(())
}

pub(super) fn create(
    token: &str,
    team: &read::Team,
    name: &str,
) -> Result<read::Site, &'static str> {
    if !valid_name(name) || (!token.is_empty() && name.contains(token)) {
        return Err(INVALID_NAME);
    }
    if !valid_name(&team.slug) || (!token.is_empty() && team.slug.contains(token)) {
        return Err(TEAM_CHANGED);
    }
    // The caller has verified the reviewed team and committed the create
    // intent before entering this single provider mutation.
    let path = format!("/{}/sites", team.slug);
    let body =
        serde_json::to_vec(&json!({"name": name, "force_ssl": true})).map_err(|_| INVALID_NAME)?;
    // Once this returns success, any missing or mismatched identity is an
    // uncertain mutation outcome. Issue exactly one POST and never retry it.
    let value = http::request(token, "POST", &path, Some(&body), false)?;
    if value["name"].as_str() != Some(name)
        || value["account_id"].as_str() != Some(team.id.as_str())
    {
        return Err(UNKNOWN);
    }
    let site = read::parse_site(&value, token).map_err(|_| UNKNOWN)?;
    if site.name != name {
        return Err(UNKNOWN);
    }
    Ok(site)
}
