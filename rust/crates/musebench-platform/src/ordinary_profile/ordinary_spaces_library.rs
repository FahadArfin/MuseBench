use serde::Deserialize;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashSet};
use zeroize::Zeroize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved<'a> {
    version: u32,
    #[serde(borrow)]
    active_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    connections: Vec<Connection<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    space_id: Cow<'a, str>,
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow)]
    token: Cow<'a, str>,
    #[serde(borrow)]
    url: Cow<'a, str>,
    #[serde(default)]
    local: bool,
}

impl Drop for Connection<'_> {
    fn drop(&mut self) {
        if let Cow::Owned(token) = &mut self.token {
            token.zeroize();
        }
    }
}

pub(super) fn uuid(value: &str) -> bool {
    value.len() == 36 && value.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    })
}

fn origin(value: &str) -> Option<String> {
    if value.encode_utf16().count() > 1000 { return None; }
    let url = url::Url::parse(value).ok()?;
    (url.username().is_empty() && url.password().is_none()
        && url.path() == "/" && url.query().is_none() && url.fragment().is_none()
        && (url.scheme() == "https" || url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))))
        .then(|| url.origin().ascii_serialization())
}

pub(super) fn project(bytes: &[u8]) -> Option<Value> {
    project_membership(bytes, false).map(|(state,_)|state)
}

pub(super) struct LocalMembership {
    pub space: String,
    pub origin: String,
    pub token_hash: zeroize::Zeroizing<String>,
}

pub(super) fn project_membership(bytes: &[u8], with_active: bool) -> Option<(Value, Option<LocalMembership>)> {
    let mut membership = None;
    let state = project_local(bytes, |row, origin, active| {
        if with_active && active {
            membership = Some(local_membership(row, origin));
        }
    })?;
    Some((state, membership))
}

pub(super) fn owned_memberships(bytes: &[u8]) -> Option<Vec<LocalMembership>> {
    let mut memberships = Vec::new();
    project_local(bytes, |row, origin, _| memberships.push(local_membership(row, origin)))?;
    Some(memberships)
}

fn local_membership(row: &Connection<'_>, origin: String) -> LocalMembership {
    use sha2::{Digest, Sha256};
    LocalMembership {
        space: row.space_id.to_string(),
        origin,
        token_hash: zeroize::Zeroizing::new(format!("{:x}", Sha256::digest(row.token.as_bytes()))),
    }
}

fn project_local(bytes: &[u8], mut visit: impl FnMut(&Connection<'_>, String, bool)) -> Option<Value> {
    let saved: Saved = serde_json::from_slice(bytes).ok()?;
    if saved.version != 1 || saved.connections.len() > 100 { return None; }
    let mut ids = HashSet::new();
    let mut local = Vec::new();
    let mut active = None;
    for row in &saved.connections {
        let origin = origin(&row.url)?;
        if !uuid(&row.id) || !uuid(&row.space_id) || !ids.insert(row.id.as_ref())
            || row.name.trim().is_empty() || row.name.encode_utf16().count() > 100
            || row.token.len() != 43 || !row.token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            { return None; }
        // Show supported saved guests by name without sending credentials. A
        // guest must be explicitly reviewed before its token is used again.
        let guest = !row.local && super::guest_transport::canonical_origin(&row.url).as_deref() == Some(row.url.as_ref());
        if row.local || guest {
            local.push(if guest { json!({"id":row.id,"name":row.name,"guest":true,"origin":origin}) } else { json!({"id":row.id,"name":row.name}) });
            if row.local {
                let is_active = saved.active_id.as_deref() == Some(row.id.as_ref());
                if is_active { active = Some(row.id.as_ref()); }
                visit(row, origin, is_active);
            }
        }
    }
    Some(json!({"serial":0,"spaces":local,"activeId":active,"snapshot":null,"page":null,
        "history":[],"discussion":{"offset":0,"total":0,"items":[]},"conflict":false}))
}
