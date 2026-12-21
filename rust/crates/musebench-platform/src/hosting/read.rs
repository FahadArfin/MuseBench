// Bounded projections of the Netlify read-only API. Retain no raw responses
// or credentials, and require the requested site/deploy identity on detail reads.
use serde_json::Value;
use std::collections::BTreeSet;

const INVALID: &str = "Netlify returned an invalid or ambiguous response.";
const BAD_ID: &str = "Invalid Netlify identifier.";
const LIMITED: &str =
    "Netlify returned too many results. Use the provider dashboard to locate this entry.";
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 10;

#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub label: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Team {
    pub id: String,
    pub label: String,
    pub slug: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub published_id: Option<String>,
    pub account_id: Option<String>,
    publication_present: bool,
}

impl Site {
    /// A list row can omit ownership or publication fields. Compare those
    /// fields whenever the list actually disclosed them; mutation detail
    /// reads independently require both fields.
    pub(super) fn matches_list_entry(&self, listed: &Self) -> bool {
        self.id == listed.id && self.name == listed.name && self.url == listed.url
            && listed.account_id.as_ref().is_none_or(|account| self.account_id.as_ref() == Some(account))
            && (!listed.publication_present || (self.publication_present && self.published_id == listed.published_id))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Deploy {
    pub id: String,
    pub site_id: String,
    pub state: String,
    pub url: Option<String>,
}

type Result<T> = std::result::Result<T, &'static str>;

fn identifier(value: &str) -> Result<&str> {
    let bytes = value.as_bytes();
    if !(1..=128).contains(&bytes.len())
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-'))
    {
        return Err(BAD_ID);
    }
    Ok(value)
}

fn contains_token(value: &str, token: &str) -> bool {
    !token.is_empty() && value.contains(token)
}

fn response_id(value: &Value, token: &str) -> Result<String> {
    let id = identifier(value.as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
    if contains_token(id, token) {
        return Err(INVALID);
    }
    Ok(id.to_owned())
}

fn slug(value: &Value, token: &str) -> Result<String> {
    let s = value.as_str().ok_or(INVALID)?;
    let bytes = s.as_bytes();
    let alphanumeric = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !(1..=63).contains(&bytes.len())
        || !alphanumeric(bytes[0])
        || !alphanumeric(bytes[bytes.len() - 1])
        || !bytes.iter().all(|b| alphanumeric(*b) || *b == b'-')
        || contains_token(s, token)
    {
        return Err(INVALID);
    }
    Ok(s.to_owned())
}

fn label(value: &Value, fallback: &str, token: &str) -> String {
    let value = value.as_str().unwrap_or(fallback);
    // Drop an echoed credential before forming any display projection.
    let value = if contains_token(value, token) {
        fallback
    } else {
        value
    };
    let mut units = 0;
    let clean: String = value
        .chars()
        // Direction overrides can disguise the reviewed provider identity.
        .filter(|c| !c.is_control() && !matches!(*c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take_while(|c| {
            units += c.len_utf16();
            units <= 160
        })
        .collect();
    if clean.trim().is_empty() || contains_token(&clean, token) { fallback.to_owned() } else { clean }
}

fn secure_url(value: &Value, token: &str) -> Option<String> {
    let raw = value.as_str()?;
    if raw.encode_utf16().count() > 2048
        || contains_token(raw, token)
        || raw.chars().any(char::is_control)
        || raw.contains('\\')
    {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let host = match url.host()? {
        url::Host::Domain(domain) => domain.trim_end_matches('.'),
        _ => return None,
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_some()
        || !host.contains('.')
        || host.ends_with(".localhost")
        || host.ends_with(".local")
    {
        return None;
    }
    let result = url.to_string();
    if result.encode_utf16().count() > 2048 || contains_token(&result, token) {
        return None;
    }
    Some(result)
}

pub(super) fn parse_site(value: &Value, token: &str) -> Result<Site> {
    if !value.is_object() {
        return Err(INVALID);
    }
    let id = response_id(&value["id"], token)?;
    let published_id = match value.get("published_deploy") {
        None | Some(Value::Null) => None,
        Some(deploy) if deploy.is_object() => {
            if let Some(site) = deploy.get("site_id").filter(|v| !v.is_null()) {
                if site.as_str() != Some(id.as_str()) {
                    return Err(INVALID);
                }
            }
            Some(response_id(&deploy["id"], token)?)
        }
        _ => return Err(INVALID),
    };
    Ok(Site {
        name: label(&value["name"], &id, token),
        url: secure_url(&value["ssl_url"], token),
        id,
        published_id,
        account_id: match value.get("account_id") {
            None | Some(Value::Null) => None,
            Some(value) => Some(response_id(value, token)?),
        },
        publication_present: value.get("published_deploy").is_some(),
    })
}

pub(super) fn parse_deploy(value: &Value, token: &str, site_id: &str) -> Result<Deploy> {
    identifier(site_id)?;
    if !value.is_object()
        || value["site_id"].as_str() != Some(site_id)
        || contains_token(site_id, token)
    {
        return Err(INVALID);
    }
    let id = response_id(&value["id"], token)?;
    let state = value["state"]
        .as_str()
        .filter(|s| {
            (1..=40).contains(&s.len())
                && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                && !contains_token(s, token)
        })
        .ok_or(INVALID)?;
    if let Some(required) = value.get("required").filter(|v| !v.is_null()) {
        let digests = required
            .as_array()
            .filter(|a| a.len() <= 200)
            .ok_or(INVALID)?;
        if digests.iter().any(|digest| {
            digest.as_str().is_none_or(|s| {
                s.len() != 40
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        }) {
            return Err(INVALID);
        }
    }
    Ok(Deploy {
        id,
        site_id: site_id.to_owned(),
        state: state.to_owned(),
        url: secure_url(&value["deploy_ssl_url"], token),
    })
}

pub(super) fn identity(token: &str) -> Result<Account> {
    let value = super::http::request(token, "GET", "/user", None, false)?;
    if !value.is_object() {
        return Err(INVALID);
    }
    Ok(Account {
        id: response_id(&value["id"], token)?,
        label: label(&value["full_name"], "Netlify account", token),
    })
}

pub(super) fn teams(token: &str) -> Result<Vec<Team>> {
    let value = super::http::request(token, "GET", "/accounts", None, false)?;
    let rows = value
        .as_array()
        .filter(|v| v.len() <= 1000)
        .ok_or(INVALID)?;
    let mut ids = BTreeSet::new();
    let mut slugs = BTreeSet::new();
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        if !row.is_object() {
            return Err(INVALID);
        }
        let id = response_id(&row["id"], token)?;
        let slug = slug(&row["slug"], token)?;
        if !ids.insert(id.clone()) || !slugs.insert(slug.clone()) {
            return Err(INVALID);
        }
        result.push(Team {
            id,
            label: label(&row["name"], &slug, token),
            slug,
        });
    }
    Ok(result)
}

fn pages<T>(
    token: &str,
    path: &str,
    parse: impl Fn(&Value) -> Result<T>,
    id: impl Fn(&T) -> &str,
) -> Result<Vec<T>> {
    collect_pages(
        path,
        |url| super::http::request(token, "GET", url, None, false),
        parse,
        id,
    )
}

fn collect_pages<T>(
    path: &str,
    mut fetch: impl FnMut(&str) -> Result<Value>,
    parse: impl Fn(&Value) -> Result<T>,
    id: impl Fn(&T) -> &str,
) -> Result<Vec<T>> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for page in 1..=MAX_PAGES {
        let value = fetch(&format!("{path}?per_page={PAGE_SIZE}&page={page}"))?;
        let rows = value
            .as_array()
            .filter(|v| v.len() <= PAGE_SIZE)
            .ok_or(INVALID)?;
        for row in rows {
            let entry = parse(row)?;
            if !seen.insert(id(&entry).to_owned()) {
                return Err(INVALID);
            }
            result.push(entry);
        }
        if rows.len() < PAGE_SIZE {
            return Ok(result);
        }
    }
    Err(LIMITED)
}

pub(super) fn sites(token: &str) -> Result<Vec<Site>> {
    pages(
        token,
        "/sites",
        |value| parse_site(value, token),
        |entry| &entry.id,
    )
}

pub(super) fn deployments(token: &str, site_id: &str) -> Result<Vec<Deploy>> {
    identifier(site_id)?;
    if contains_token(site_id, token) {
        return Err(BAD_ID);
    }
    pages(
        token,
        &format!("/sites/{site_id}/deploys"),
        |value| parse_deploy(value, token, site_id),
        |entry| &entry.id,
    )
}

pub(super) fn site(token: &str, site_id: &str) -> Result<Site> {
    read_site(token, site_id, false)
}
pub(super) fn site_with_publication(token: &str, site_id: &str) -> Result<Site> {
    read_site(token, site_id, true)
}

pub(super) fn site_for_mutation(token: &str, site_id: &str) -> Result<Site> {
    require_mutation_fields(read_site(token, site_id, false)?)
}

fn require_mutation_fields(site: Site) -> Result<Site> {
    if site.account_id.is_none() || !site.publication_present {
        return Err(INVALID);
    }
    Ok(site)
}
fn read_site(token: &str, site_id: &str, require_pointer: bool) -> Result<Site> {
    identifier(site_id)?;
    if contains_token(site_id, token) {
        return Err(BAD_ID);
    }
    let value = super::http::request(token, "GET", &format!("/sites/{site_id}"), None, false)?;
    if require_pointer && value.get("published_deploy").is_none() {return Err(INVALID)}
    let result = parse_site(&value, token)?;
    if result.id != site_id {
        return Err(INVALID);
    }
    Ok(result)
}

pub(super) fn deploy(token: &str, site_id: &str, deploy_id: &str) -> Result<Deploy> {
    identifier(site_id)?;
    identifier(deploy_id)?;
    if contains_token(site_id, token) || contains_token(deploy_id, token) {
        return Err(BAD_ID);
    }
    let value = super::http::request(
        token,
        "GET",
        &format!("/sites/{site_id}/deploys/{deploy_id}"),
        None,
        false,
    )?;
    let result = parse_deploy(&value, token, site_id)?;
    if result.id != deploy_id {
        return Err(INVALID);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mutation_site_requires_explicit_owner_and_publication_pointer() {
        let parse = |value: Value| parse_site(&value, "fixture-secret").unwrap();
        let partial = parse(json!({"id":"site-1","name":"Example"}));
        assert!(require_mutation_fields(partial.clone()).is_err());
        assert!(require_mutation_fields(parse(json!({"id":"site-1","name":"Example","account_id":"owner-1"}))).is_err());
        assert!(require_mutation_fields(parse(json!({"id":"site-1","name":"Example","published_deploy":null}))).is_err());
        let detail = require_mutation_fields(parse(json!({"id":"site-1","name":"Example","account_id":"owner-1","published_deploy":{"id":"deploy-1"}}))).unwrap();
        assert!(detail.matches_list_entry(&partial));
        let unpublished = require_mutation_fields(parse(json!({"id":"site-1","name":"Example","account_id":"owner-1","published_deploy":null}))).unwrap();
        assert!(!detail.matches_list_entry(&unpublished));
        let moved = require_mutation_fields(parse(json!({"id":"site-1","name":"Example","account_id":"owner-2","published_deploy":{"id":"deploy-1"}}))).unwrap();
        assert!(!detail.matches_list_entry(&moved));
        assert!(detail != moved);
        assert!(parse_site(&json!({"id":"site-1","account_id":"fixture-secret"}), "fixture-secret").is_err());
    }

    #[test]
    fn provider_site_projection_removes_direction_overrides_and_has_fallback() {
        let site = parse_site(&json!({"id":"site-1","name":"Public\u{202e}example\u{202c}"}), "fixture-secret").unwrap();
        assert_eq!(site.name, "Publicexample");
        let empty = parse_site(&json!({"id":"site-2","name":" \u{2066}\u{2069} "}), "fixture-secret").unwrap();
        assert_eq!(empty.name, "site-2");
        let echoed = parse_site(&json!({"id":"site-4","name":"fixture-\u{202e}secret"}), "fixture-secret").unwrap();
        assert_eq!(echoed.name, "site-4");
        let normal = parse_site(&json!({"id":"site-3","name":"Example 🧭"}), "fixture-secret").unwrap();
        assert_eq!(normal.name, "Example 🧭");
    }

    #[test]
    fn provider_detail_requires_exact_site_and_valid_deploy_shape() {
        let valid = json!({"id":"deploy-1","site_id":"site-1","state":"ready",
            "deploy_ssl_url":"https://example.netlify.app/", "required":["a".repeat(40)]});
        let deploy = parse_deploy(&valid, "fixture-secret", "site-1").unwrap();
        assert_eq!(deploy.id, "deploy-1");
        assert_eq!(deploy.site_id, "site-1");
        assert_eq!(deploy.state, "ready");
        assert_eq!(deploy.url.as_deref(), Some("https://example.netlify.app/"));
        assert!(parse_deploy(&valid, "fixture-secret", "site-2").is_err());
        let mut invalid = valid.clone();
        invalid["required"] = json!(["../other"]);
        assert!(parse_deploy(&invalid, "fixture-secret", "site-1").is_err());
        invalid = valid.clone();
        invalid["state"] = json!("ready<script>");
        assert!(parse_deploy(&invalid, "fixture-secret", "site-1").is_err());
        let site = json!({"id":"site-1","name":"Example","ssl_url":"https://example.netlify.app/",
            "published_deploy":{"id":"deploy-1","site_id":"site-2"}});
        assert!(parse_site(&site, "fixture-secret").is_err());
    }

    #[test]
    fn provider_projection_excludes_credential_echo_and_unsafe_urls() {
        let token = "fixture-secret-token";
        let site = parse_site(
            &json!({"id":"site-1","name":format!("Echo {token}"),
            "ssl_url":format!("https://example.netlify.app/{token}"),
            "published_deploy":{"id":"deploy-1","site_id":"site-1"}}),
            token,
        )
        .unwrap();
        assert_eq!(site.name, "site-1");
        assert!(site.url.is_none());
        assert_eq!(site.published_id.as_deref(), Some("deploy-1"));
        assert!(parse_site(&json!({"id":token}), token).is_err());
        assert!(
            parse_deploy(
                &json!({"id":"deploy","site_id":"site-1","state":"ready"}),
                "deploy",
                "site-1"
            )
            .is_err()
        );
        for invalid in [
            "http://example.netlify.app/",
            "https://user@example.netlify.app/",
            "https://example.netlify.app/?secret=x",
            "https://example.netlify.app/#secret",
            "https://example.netlify.app:444/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://example.local./",
            "https://example.localhost/",
            "https://example.netlify.app/\\other",
        ] {
            assert!(secure_url(&json!(invalid), token).is_none(), "{invalid}");
        }
        assert_eq!(
            secure_url(&json!("https://example.netlify.app"), token).as_deref(),
            Some("https://example.netlify.app/")
        );
        assert_eq!(label(&json!("A\nB\u{7f}"), "Fallback", token), "AB");
        assert!(
            label(&json!("🧭".repeat(100)), "Fallback", token)
                .encode_utf16()
                .count()
                <= 160
        );
    }

    #[test]
    fn identifiers_reject_paths_and_non_ascii_forms() {
        for invalid in [
            "", "/sites/x", "../x", "x?query", "x%2f", "x y", "_x", "-x", "x:port", "x\\y", "月",
        ] {
            assert!(identifier(invalid).is_err());
        }
        assert!(identifier(&"a".repeat(129)).is_err());
        assert_eq!(identifier("Site_01-a").unwrap(), "Site_01-a");
    }

    #[test]
    fn pagination_stops_at_short_page_and_rejects_duplicate_or_unbounded_results() {
        let mut calls = 0;
        let values = collect_pages(
            "/sites",
            |path| {
                calls += 1;
                assert_eq!(path, format!("/sites?per_page=100&page={calls}"));
                Ok(if calls == 1 {
                    json!(
                        (0..100)
                            .map(|n| json!({"id":format!("s-{n}")}))
                            .collect::<Vec<_>>()
                    )
                } else {
                    json!([{"id":"last"}])
                })
            },
            |value| parse_site(value, "fixture-secret"),
            |site| site.id.as_str(),
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(values.len(), 101);
        let duplicate = collect_pages(
            "/sites",
            |_| Ok(json!([{"id":"same"},{"id":"same"}])),
            |value| parse_site(value, "fixture-secret"),
            |site| site.id.as_str(),
        );
        assert!(duplicate.is_err());
        let mut calls = 0;
        let full = collect_pages(
            "/sites",
            |_| {
                calls += 1;
                Ok(json!(
                    (0..100)
                        .map(|n| json!({"id":format!("s-{calls}-{n}")}))
                        .collect::<Vec<_>>()
                ))
            },
            |value| parse_site(value, "fixture-secret"),
            |site| site.id.as_str(),
        );
        assert!(matches!(full, Err(LIMITED)));
        assert_eq!(calls, 10);
        assert!(
            collect_pages(
                "/sites",
                |_| Ok(json!(
                    (0..101)
                        .map(|n| json!({"id":format!("s-{n}")}))
                        .collect::<Vec<_>>()
                )),
                |value| parse_site(value, "fixture-secret"),
                |site| site.id.as_str()
            )
            .is_err()
        );
    }
}
