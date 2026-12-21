impl OrdinaryLocalSpaces {
    /// Compare the authenticated people set visible to the user before issuing
    /// one owner command. A missing or divergent acknowledgement fences replay.
    fn guest_people(&mut self, p: &Value, deadline: Instant) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        let session = self.guest_session.as_ref().ok_or(Stale)?;
        let view = &session.view;
        let serial = view["serial"]
            .as_u64()
            .filter(|v| *v < 9_007_199_254_740_991)
            .ok_or(Stale)?;
        if p["serial"] != serial {
            return Err(Stale);
        }
        let op = p["operation"].as_str().ok_or(Rejected)?;
        let key = match op {
            "reviewPeople" => None,
            "invite" => Some("role"),
            "removeMember" => Some("memberId"),
            "revokeInvite" => Some("inviteId"),
            _ => return Err(Rejected),
        };
        if key.map_or_else(
            || !exact(p, &["operation", "serial"]),
            |k| !exact(p, &["operation", "serial", k]),
        ) {
            return Err(Rejected);
        }
        let role = view["snapshot"]["self"]["role"].as_str().ok_or(Stale)?;
        if key.is_some() && role != "owner" {
            return Err(Rejected);
        }
        let saved = self
            .source
            .owner
            .as_ref()
            .ok_or(Stale)?
            .saved_guest(&session.digest, &session.id, &session.origin)
            .map_err(|_| Stale)?
            .ok_or(Stale)?;
        let people = || {
            let raw = guest_transport::request(
                &saved.origin,
                &session.peer,
                &saved.token,
                &saved.space,
                role,
                "read",
                &json!({}),
                deadline,
            )
            // A failed read before dispatch does not prove that membership
            // was revoked. Preserve connectivity details for draft recovery.
            .map_err(guest_transport::GuestError::read_error)?;
            if raw["space"]["id"] != saved.space || raw["self"] != view["snapshot"]["self"] {
                return Err(Stale);
            }
            guest_projection::people(&raw).ok_or(Stale)
        };
        let page = view["page"]["id"].as_str();
        let offset = usize::try_from(view["discussion"]["offset"].as_u64().ok_or(Stale)?)
            .map_err(|_| Stale)?;
        if self.guest_read(session, page, offset, serial, deadline)? != *view {
            return Err(Stale);
        }
        let before = people()?;
        let mut link = Value::Null;
        let (updated, public) = if let Some(key) = key {
            if session
                .reviewed_people
                .as_ref()
                .is_none_or(|(s, v)| *s != serial || v != &before)
            {
                return Err(Stale);
            }
            let target = p[key].as_str().ok_or(Rejected)?;
            let reviewed = match op {
                "invite" => matches!(target, "viewer" | "commenter" | "editor"),
                "revokeInvite" => before["invites"].as_array().is_some_and(|rows| {
                    rows.iter()
                        .any(|r| r["id"] == target && r["used"] == false && r["revoked"] == false)
                }),
                "removeMember" => {
                    view["snapshot"]["self"]["id"] != target
                        && before["members"]
                            .as_array()
                            .is_some_and(|rows| rows.iter().any(|r| r["id"] == target))
                }
                _ => false,
            };
            if !reviewed {
                return Err(Rejected);
            }
            let receipt = guest_transport::administer(
                &saved.origin,
                &session.peer,
                &saved.token,
                &saved.space,
                role,
                op,
                target,
                deadline,
            )
            .map_err(|e| match e {
                guest_transport::GuestError::UnknownOutcome => UnknownOutcome,
                guest_transport::GuestError::Connectivity(message) => SpacesRequestError::GuestConnectivity(message),
                guest_transport::GuestError::Denied | guest_transport::GuestError::Conflict => {
                    Stale
                }
                _ => Rejected,
            })?;
            let mut expected = before.clone();
            if op == "invite" {
                if !exact(&receipt, &["id", "secret", "expiresAt"]) {
                    return Err(UnknownOutcome);
                }
                let id = receipt["id"]
                    .as_str()
                    .filter(|s| library::uuid(s))
                    .ok_or(UnknownOutcome)?;
                let secret = receipt["secret"]
                    .as_str()
                    .filter(|s| {
                        s.len() == 43
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    })
                    .ok_or(UnknownOutcome)?;
                let expiration = receipt["expiresAt"]
                    .as_str()
                    .filter(|s| s.len() == 24 && s.ends_with('Z'))
                    .ok_or(UnknownOutcome)?;
                let invites = expected["invites"].as_array_mut().ok_or(UnknownOutcome)?;
                if invites.iter().any(|r| r["id"] == id) {
                    return Err(UnknownOutcome);
                }
                invites.insert(0,json!({"id":id,"role":target,"used":false,"revoked":false,"expiresAt":expiration}));
                let mut url =
                    url::Url::parse("musebench-space://join").map_err(|_| UnknownOutcome)?;
                url.query_pairs_mut()
                    .append_pair("server", &saved.origin)
                    .append_pair("space", &saved.space);
                url.set_fragment(Some(secret));
                link = Value::String(url.into());
            } else {
                if receipt != json!({"ok":true}) {
                    return Err(UnknownOutcome);
                }
                if op == "revokeInvite" {
                    let invite = expected["invites"]
                        .as_array_mut()
                        .and_then(|r| r.iter_mut().find(|r| r["id"] == target))
                        .ok_or(UnknownOutcome)?;
                    invite["revoked"] = json!(true);
                } else {
                    expected["members"]
                        .as_array_mut()
                        .ok_or(UnknownOutcome)?
                        .retain(|r| r["id"] != target);
                }
            }
            let after = people().map_err(|_| UnknownOutcome)?;
            if after != expected {
                return Err(UnknownOutcome);
            }
            let next = self
                .guest_read(session, page, offset, serial + 1, deadline)
                .map_err(|_| UnknownOutcome)?;
            let mut unchanged = view.clone();
            unchanged["serial"] = json!(serial + 1);
            // The view includes public page counts and discussion, not secret invitations.
            if next != unchanged {
                return Err(UnknownOutcome);
            }
            (next, after)
        } else {
            (view.clone(), before)
        };
        let session = self.guest_session.as_mut().ok_or(Stale)?;
        session.reviewed_people = Some((updated["serial"].as_u64().ok_or(Stale)?, public.clone()));
        session.view = updated.clone();
        Ok(json!({"view":updated,"people":public,"invitation":link,"artifact":null}))
    }
}
