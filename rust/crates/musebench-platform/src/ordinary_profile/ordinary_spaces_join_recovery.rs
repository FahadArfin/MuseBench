use super::guest_transport::{canonical_origin, GuestError, GuestToken};
use super::switching::{membership_record, NewConnection};
use super::*;
use crate::protection::{open_ordinary_record, seal_ordinary_record, SecretPurpose};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Instant;
use zeroize::{Zeroize, Zeroizing};

const BAD: ProfileError = ProfileError::IdentityChanged;
const PURPOSE: &str = "MuseBench local Spaces guest join v1";
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Intent {
    purpose: String,
    marker: String,
    previous: String,
    membership: String,
    // Legacy v1 receipts contain only an explicit IPv4 loopback port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    space: String,
    display: String,
    owner: bool,
    token: String,
    received: bool,
    postimage: Option<String>,
}
impl Drop for Intent {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}
pub(super) struct JoinCheckpoint {
    plan: Intent,
    sha: [u8; 32],
    identity: Identity,
}
pub(super) struct JoinRecoveryReview {
    pub(super) id: String,
    receipt: String,
    sha: [u8; 32],
    current: String,
    peer: Option<peer::Peer>,
}
impl Intent {
    fn origin(&self) -> Option<String> {
        let origin = match (&self.origin, self.port) {
            (Some(origin), None) => origin.clone(),
            (None, Some(port)) if port != 0 && port != 80 => format!("http://127.0.0.1:{port}"),
            _ => return None,
        };
        (canonical_origin(&origin).as_deref() == Some(origin.as_str())).then_some(origin)
    }
    fn info(&self) -> Value {
        json!({"receiptId":self.membership,"origin":self.origin(),"spaceId":self.space,"displayName":self.display,
            "owner":self.owner,"phase":if self.received{"received"}else{"uncertain"}})
    }
    fn next(&self, plain: &[u8]) -> Result<Zeroizing<Vec<u8>>, ProfileError> {
        let origin = self.origin().ok_or(BAD)?;
        if library::project(plain).is_none()
            || guest_join::same_connection(plain, &origin, &self.space) != Some(false)
        {
            return Err(BAD);
        }
        let entry = NewConnection {
            id: &self.membership,
            space_id: &self.space,
            url: &origin,
            name: "Shared space",
            local: false,
            token: &self.token,
        };
        let next = membership_record(plain, &self.membership, None, Some(&entry)).ok_or(BAD)?;
        if library::project(&next).is_none() {
            return Err(BAD);
        }
        Ok(next)
    }
}
impl OrdinarySpacesOwner {
    fn join_checkpoint(&self) -> Result<Option<JoinCheckpoint>, ProfileError> {
        self.revalidate()?;
        let file = match nt_open_shared(
            Some(&self.directory.file),
            JOIN_JOURNAL,
            false,
            true,
            Some(1),
        ) {
            Ok(f) => f,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(e) => return Err(e),
        };
        let identity = file_identity(&file)?;
        let mut bytes = Zeroizing::new(creation::read_file(&file, 16 * 1024)?);
        let sha = Sha256::digest(bytes.as_slice()).into();
        let plain = open_ordinary_record(&mut bytes, SecretPurpose::Spaces).map_err(|_| BAD)?;
        let plan: Intent = serde_json::from_slice(plain).map_err(|_| BAD)?;
        if plan.purpose != PURPOSE
            || plan.marker != hash(&self.marker_bytes)
            || plan.origin().is_none()
            || !library::uuid(&plan.space)
            || !library::uuid(&plan.membership)
            || GuestToken::from_saved(&plan.token).is_none()
            || notes::text(&json!(plan.display), 100, false).is_err()
        {
            return Err(BAD);
        }
        creation::expected(&plan.previous)?;
        if let Some(s) = &plan.postimage {
            if !plan.received {
                return Err(BAD);
            }
            creation::expected(s)?.ok_or(BAD)?;
        }
        Ok(Some(JoinCheckpoint {
            plan,
            sha,
            identity,
        }))
    }
    fn save_join_checkpoint(
        &mut self,
        plan: &Intent,
        expected: Option<[u8; 32]>,
        deadline: Instant,
    ) -> Result<JoinCheckpoint, SpacesPublicationError> {
        use SpacesPublicationError::{Rejected, Unknown};
        let mut plain = Zeroizing::new(serde_json::to_vec(plan).map_err(|_| Rejected)?);
        let encrypted =
            seal_ordinary_record(&mut plain, SecretPurpose::Spaces).map_err(|_| Rejected)?;
        let sha: [u8; 32] = Sha256::digest(&encrypted).into();
        self.publish_bytes(
            "guest-join",
            JOIN_JOURNAL,
            ".space-join-",
            expected,
            &encrypted,
            deadline,
        )?;
        self.join_checkpoint()
            .map_err(|_| Unknown)?
            .filter(|v| v.sha == sha)
            .ok_or(Unknown)
    }
    pub(super) fn prepare_join_checkpoint(
        &mut self,
        membership: &str,
        origin: &str,
        space: &str,
        display: &str,
        owner: bool,
        token: &GuestToken,
        deadline: Instant,
    ) -> Result<JoinCheckpoint, SpacesPublicationError> {
        use SpacesPublicationError::Rejected;
        if self.join_checkpoint().map_err(|_| Rejected)?.is_some()
            || notes::text(&json!(display), 100, false).is_err()
        {
            return Err(Rejected);
        }
        let plan = Intent {
            purpose: PURPOSE.into(),
            marker: hash(&self.marker_bytes),
            previous: membership.into(),
            membership: notes::id().map_err(|_| Rejected)?,
            port: None,
            origin: Some(origin.into()),
            space: space.into(),
            display: display.into(),
            owner,
            token: token.expose_for_protected_publication().into(),
            received: false,
            postimage: None,
        };
        self.with_connections(|digest, plain| {
            if digest != membership {
                return Err(BAD);
            }
            let next = plan.next(plain)?;
            if next.len() as u64 > LIMIT {
                return Err(BAD);
            }
            Ok(Some(()))
        })
        .map_err(|_| Rejected)?
        .ok_or(Rejected)?;
        self.save_join_checkpoint(&plan, None, deadline)
    }
    pub(super) fn received_join(
        &mut self,
        mut checkpoint: JoinCheckpoint,
        token: &GuestToken,
        deadline: Instant,
    ) -> Result<JoinCheckpoint, SpacesPublicationError> {
        use SpacesPublicationError::Unknown;
        checkpoint.plan.token.zeroize();
        checkpoint.plan.token = token.expose_for_protected_publication().into();
        checkpoint.plan.received = true;
        // Preserve even an original hub's random grant when the saved library
        // was changed concurrently. Its merge then requires a separate review.
        checkpoint.plan.postimage = self
            .with_connections(|digest, plain| {
                if digest != checkpoint.plan.previous {
                    return Ok(None);
                }
                Ok(Some(hash(&checkpoint.plan.next(plain)?)))
            })
            .ok()
            .flatten();
        self.save_join_checkpoint(&checkpoint.plan, Some(checkpoint.sha), deadline)
            .map_err(|_| Unknown)
    }
    pub(super) fn finish_join_checkpoint(
        &self,
        checkpoint: &JoinCheckpoint,
    ) -> Result<(), ProfileError> {
        self.finish_spaces_journal(JOIN_JOURNAL, checkpoint.sha, checkpoint.identity)
    }
    pub(super) fn install_join(
        &mut self,
        p: &JoinCheckpoint,
        deadline: Instant,
    ) -> Result<Option<(String, String)>, ProfileError> {
        let Some(expected) = p.plan.postimage.as_ref() else {
            return Ok(None);
        };
        let current = self
            .with_connections(|s, b| Ok(Some((s.to_owned(), hash(b)))))?
            .ok_or(BAD)?;
        if &current.1 != expected {
            if current.0 != p.plan.previous {
                return Ok(None);
            }
            let cipher = self
                .with_connections(|digest, plain| {
                    if digest != p.plan.previous {
                        return Err(BAD);
                    }
                    let mut next = p.plan.next(plain)?;
                    if &hash(&next) != expected {
                        return Err(BAD);
                    }
                    Ok(Some(
                        seal_ordinary_record(&mut next, SecretPurpose::Spaces).map_err(|_| BAD)?,
                    ))
                })?
                .ok_or(BAD)?;
            self.publish_bytes(
                "connections",
                "connections.bin",
                ".connections-",
                creation::expected(&p.plan.previous)?,
                &cipher,
                deadline,
            )
            .map_err(|_| BAD)?;
        }
        let digest = self
            .with_connections(|digest, plain| {
                if &hash(plain) != expected {
                    return Err(BAD);
                }
                Ok(Some(digest.to_owned()))
            })?
            .ok_or(BAD)?;
        self.finish_join_checkpoint(p)?;
        Ok(Some((p.plan.membership.clone(), digest)))
    }
    // Recovery at open uses the durable response and the exact original
    // connections preimage. An unconfirmed redemption never starts a network request.
    pub(super) fn pending_join(
        &mut self,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let Some(p) = self.join_checkpoint()? else {
            return Ok(None);
        };
        if p.plan.postimage.is_some() && self.install_join(&p, deadline)?.is_some() {
            return Ok(None);
        }
        Ok(Some(p.plan.info()))
    }
    pub(super) fn review_join_recovery(
        &self,
        receipt: &str,
    ) -> Result<(JoinRecoveryReview, Value), ProfileError> {
        let p = self
            .join_checkpoint()?
            .filter(|p| p.plan.membership == receipt)
            .ok_or(BAD)?;
        let peer = if !p.plan.received {
            Some(peer::Peer::review_origin(&p.plan.origin().ok_or(BAD)?).map_err(|_| BAD)?)
        } else {
            None
        };
        let rid = notes::id()?;
        let current = self
            .with_connections(|digest, _| Ok(Some(digest.to_owned())))?
            .ok_or(BAD)?;
        let mut info = p.plan.info();
        info["reviewId"] = json!(rid);
        info["peer"] = json!(peer.as_ref().map(|p| p.label()));
        Ok((
            JoinRecoveryReview {
                id: rid,
                receipt: receipt.into(),
                sha: p.sha,
                current,
                peer,
            },
            info,
        ))
    }
    pub(super) fn resolve_join(
        &mut self,
        r: JoinRecoveryReview,
        receipt: &str,
        deadline: Instant,
    ) -> Result<Option<Value>, SpacesPublicationError> {
        use SpacesPublicationError::{Rejected, Unknown};
        let p = self
            .join_checkpoint()
            .map_err(|_| Rejected)?
            .filter(|p| p.plan.membership == receipt && r.receipt == receipt && r.sha == p.sha)
            .ok_or(Rejected)?;
        if p.plan.received {
            if self
                .install_join(&p, deadline)
                .map_err(|_| Unknown)?
                .is_some()
            {
                return Ok(None);
            }
            let mut p = p;
            let after = self
                .with_connections(|digest, plain| {
                    if digest != r.current {
                        return Err(BAD);
                    }
                    Ok(Some(hash(&p.plan.next(plain)?)))
                })
                .map_err(|_| Rejected)?
                .ok_or(Rejected)?;
            p.plan.previous = r.current;
            p.plan.postimage = Some(after);
            let p = self.save_join_checkpoint(&p.plan, Some(p.sha), deadline)?;
            self.install_join(&p, deadline)
                .map_err(|_| Unknown)?
                .ok_or(Unknown)?;
            return Ok(None);
        }
        let peer = r.peer.ok_or(Rejected)?;
        let candidate = GuestToken::from_saved(&p.plan.token).ok_or(Rejected)?;
        let result = guest_transport::request(
            &p.plan.origin().ok_or(Rejected)?,
            &peer,
            &candidate,
            &p.plan.space,
            "viewer",
            "read",
            &json!({}),
            deadline,
        );
        let snapshot = match result {
            Ok(v) => v,
            Err(GuestError::Denied) => {
                let mut info = p.plan.info();
                info["unconfirmed"] = true.into();
                return Ok(Some(info));
            }
            Err(_) => return Err(Rejected),
        };
        if snapshot["space"]["id"] != p.plan.space
            || snapshot["self"]["name"] != p.plan.display
            || p.plan.owner != (snapshot["self"]["role"] == "owner")
            || guest_projection::people(&snapshot).is_none()
        {
            return Err(Rejected);
        }
        let p = self.received_join(p, &candidate, deadline)?;
        self.install_join(&p, deadline)
            .map_err(|_| Unknown)?
            .ok_or(Unknown)?;
        Ok(None)
    }
    pub(super) fn dismiss_join(&mut self, receipt: &str, phase: &str) -> Result<(), ProfileError> {
        let p = self
            .join_checkpoint()?
            .filter(|p| p.plan.membership == receipt && p.plan.info()["phase"] == phase)
            .ok_or(BAD)?;
        self.finish_join_checkpoint(&p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_https_join_journal_preserves_legacy_port_and_full_origin() {
        let mut value = json!({"purpose":PURPOSE,"marker":"marker","previous":"missing",
            "membership":"10000000-0000-0000-0000-000000000001","port":32117,
            "space":"10000000-0000-0000-0000-000000000002","display":"Guest",
            "owner":false,"token":"x".repeat(43),"received":false,"postimage":null});
        let legacy: Intent = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(legacy.origin().as_deref(), Some("http://127.0.0.1:32117"));
        assert_eq!(serde_json::to_value(&legacy).unwrap(), value);
        value["origin"] = json!("https://spaces.example.com:8443");
        let ambiguous: Intent = serde_json::from_value(value.clone()).unwrap();
        assert!(ambiguous.origin().is_none());
        value.as_object_mut().unwrap().remove("port");
        let remote: Intent = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(remote.origin().as_deref(), Some("https://spaces.example.com:8443"));
        assert_eq!(serde_json::to_value(&remote).unwrap(), value);
        value["origin"] = json!("https://spaces.example.com:8443/path");
        let invalid: Intent = serde_json::from_value(value).unwrap();
        assert!(invalid.origin().is_none());
    }
}
