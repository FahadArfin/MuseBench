use super::*;
use crate::protection::{SecretPurpose, seal_ordinary_record};
use SpacesPublicationError::{Rejected, Unknown};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use std::{collections::BTreeMap, time::Instant};
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope<'a> {
    version: u32,
    active_id: Option<&'a str>,
    #[serde(borrow)]
    connections: Vec<&'a RawValue>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Selected<'a> {
    version: u32,
    active_id: &'a str,
    connections: Vec<Entry<'a>>,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Entry<'a> {
    Retained(BTreeMap<&'a str, &'a RawValue>),
    Created(&'a NewConnection<'a>),
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewConnection<'a> {
    pub(super) id: &'a str,
    pub(super) space_id: &'a str,
    pub(super) url: &'a str,
    pub(super) name: &'a str,
    pub(super) local: bool,
    pub(super) token: &'a str,
}

/// Keep tokens borrowed in the protected plaintext buffer. Only original
/// canonical records qualify for a rewrite. An already-open Space may have
/// presented a newer name since the original client last persisted its store.
pub(super) fn membership_record(
    plain: &[u8],
    target: &str,
    review: Option<&Value>,
    added: Option<&NewConnection>,
) -> Option<Zeroizing<Vec<u8>>> {
    let input: Envelope = serde_json::from_slice(plain).ok()?;
    if input.version != 1 || input.connections.len() + usize::from(added.is_some()) > 100 {
        return None;
    }
    let mut rows = Vec::with_capacity(input.connections.len());
    // The reviewed snapshot identifies the connection whose live name was read.
    // A returning guest may have selected a different previously saved connection.
    let reviewed_membership = review.and_then(|v| v["activeId"].as_str()).or(input.active_id);
    let previous_name = review
        .and_then(|state| state["snapshot"]["space"]["name"].as_str())
        .map(serde_json::value::to_raw_value)
        .transpose()
        .ok()?;
    for raw in input.connections {
        let mut fields: BTreeMap<&str, &RawValue> = serde_json::from_str(raw.get()).ok()?;
        if fields.len() != 6
            || !["id", "spaceId", "url", "name", "local", "token"]
                .iter()
                .all(|k| fields.contains_key(k))
        {
            return None;
        }
        let id: &str = serde_json::from_str(fields["id"].get()).ok()?;
        let origin: &str = serde_json::from_str(fields["url"].get()).ok()?;
        if url::Url::parse(origin).ok()?.origin().ascii_serialization() != origin {
            return None;
        }
        if Some(id) == reviewed_membership {
            if let Some(name) = previous_name.as_deref() {
                fields.insert("name", name);
            }
        }
        rows.push(Entry::Retained(fields));
    }
    if let Some(created) = added {
        rows.push(Entry::Created(created));
    }
    serde_json::to_vec(&Selected {
        version: 1,
        active_id: target,
        connections: rows,
    })
    .ok()
    .map(Zeroizing::new)
}

pub(crate) struct SwitchedSpace {
    pub membership: String,
    pub database: String,
    pub state: Value,
}
impl OrdinarySpacesOwner {
    pub(crate) fn switch_local(
        &mut self,
        membership: &str,
        review: Option<(&str, &Value)>,
        target: &str,
        serial: u64,
        deadline: Instant,
    ) -> Result<Option<SwitchedSpace>, SpacesPublicationError> {
        if self.unknown {
            return Err(Unknown);
        }
        if !library::uuid(target)
            || serial == 0
            || serial > 9_007_199_254_740_991
            || Instant::now() >= deadline
        {
            return Err(Rejected);
        }
        let prepared = self
            .with_connections(|digest, plain| {
                if digest != membership {
                    return Err(ProfileError::IdentityChanged);
                }
                let Some((before, current_auth)) =
                    library::project_membership(plain, review.is_some())
                else {
                    return Ok(None);
                };
                if !before["spaces"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["id"] == target))
                {
                    return Ok(None);
                }
                // Reconstruct the old visible grant before letting its possibly fresher
                // display name enter the protected file, or acting on an old note selection.
                let _prior = if let Some((expected, state)) = review {
                    let old_serial = state["serial"]
                        .as_u64()
                        .ok_or(ProfileError::IdentityChanged)?;
                    let offset = state["discussion"]["offset"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n < 200 && n % 5 == 0)
                        .ok_or(ProfileError::IdentityChanged)?;
                    let auth = current_auth.ok_or(ProfileError::IdentityChanged)?;
                    let value = self
                        .pin_view(
                            before.clone(),
                            &auth,
                            state["page"]["id"].as_str(),
                            offset,
                            old_serial,
                            deadline,
                        )?
                        .ok_or(ProfileError::IdentityChanged)?;
                    if value.digest != expected || value.state != *state {
                        return Err(ProfileError::IdentityChanged);
                    }
                    Some(value)
                } else {
                    None
                };
                let Some(mut changed) =
                    membership_record(plain, target, review.map(|(_, state)| state), None)
                else {
                    return Ok(None);
                };
                let Some((base, Some(auth))) = library::project_membership(&changed, true) else {
                    return Ok(None);
                };
                let Some(held) = self.pin_view(base, &auth, None, 0, serial, deadline)? else {
                    return Ok(None);
                };
                if let Some((expected, state)) = review {
                    if held.digest != expected || state["activeId"] != before["activeId"] {
                        return Err(ProfileError::IdentityChanged);
                    }
                }
                if !serde_json::to_vec(&held.state).is_ok_and(|b| b.len() <= 800000) {
                    return Ok(None);
                }
                let cipher = seal_ordinary_record(&mut changed, SecretPurpose::Spaces)
                    .map_err(|_| ProfileError::IdentityChanged)?;
                Ok(Some((cipher, held)))
            })
            .map_err(|_| Rejected)?;
        let Some((cipher, held)) = prepared else {
            return Ok(None);
        };
        let mut old = [0; 32];
        if membership.len() != 64 || !membership.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Rejected);
        }
        for (i, b) in old.iter_mut().enumerate() {
            *b = u8::from_str_radix(&membership[2 * i..2 * i + 2], 16).map_err(|_| Rejected)?;
        }
        if Instant::now() >= deadline || cipher.len() as u64 > LIMIT {
            return Err(Rejected);
        }
        self.publish_bytes(
            "connections",
            "connections.bin",
            ".connections-",
            Some(old),
            &cipher,
            deadline,
        )?;
        let next = Sha256::digest(&cipher);
        let membership = format!("{next:x}");
        let Some((database, state)) = self
            .cold_view(&membership, None, 0, serial, deadline)
            .map_err(|_| Unknown)?
        else {
            return Err(Unknown);
        };
        if database != held.digest || state != held.state {
            return Err(Unknown);
        }
        Ok(Some(SwitchedSpace {
            membership,
            database,
            state,
        }))
    }
}

impl OrdinarySpacesOwner {
    pub(super) fn publish_bytes(
        &mut self,
        phase: &str,
        destination: &str,
        prefix: &str,
        expected: Option<[u8; 32]>,
        cipher: &[u8],
        deadline: Instant,
    ) -> Result<(), SpacesPublicationError> {
        let leaf = format!("{prefix}{}.tmp", notes::id().map_err(|_| Rejected)?);
        let identity = write_private_stage(&self.directory.file, &leaf, cipher, || Instant::now() < deadline)
            .map_err(|error| match error {
                ProfileError::CleanupUnknownAfterCreationFailed | ProfileError::CleanupUnknownAfterInvalidRequest => {
                    self.unknown = true;
                    Unknown
                }
                _ => Rejected,
            })?;
        let next = Sha256::digest(cipher);
        if let Err(error) = self.publish_owned(
            phase,
            &leaf,
            destination,
            cipher.len() as u64,
            expected,
            next.into(),
        ) {
            // Only delete the exact staged file. If cleanup cannot be
            // confirmed, prevent further publication until recovery.
            let cleaned = file_open(&self.directory.file, &leaf, true)
                .ok()
                .is_some_and(|file| {
                    check_regular(&file, identity).is_ok()
                        && mark_delete_on_close(&file).is_ok()
                });
            if !cleaned {
                self.unknown = true;
                return Err(Unknown);
            }
            return Err(error);
        }
        Ok(())
    }
}
