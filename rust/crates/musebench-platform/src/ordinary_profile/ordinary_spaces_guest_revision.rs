struct GuestPageContent {
    view: Value,
    hash: Option<String>,
    artifact: Option<Value>,
}

// A failed follow-up read is not evidence that the membership was revoked.
// Preserve transport failures so the desktop keeps parked drafts hidden but
// retained; all other unverified replies keep the existing stale behavior.
fn revision_recheck_error(error: SpacesRequestError) -> SpacesRequestError {
    match error {
        SpacesRequestError::GuestConnectivity(message) => SpacesRequestError::GuestConnectivity(message),
        _ => SpacesRequestError::Stale,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn revision_recheck_keeps_connectivity_distinct_from_stale() {
    assert!(matches!(revision_recheck_error(SpacesRequestError::GuestConnectivity("offline")),
        SpacesRequestError::GuestConnectivity("offline")));
    assert!(matches!(revision_recheck_error(SpacesRequestError::Stale), SpacesRequestError::Stale));
    assert!(matches!(revision_recheck_error(SpacesRequestError::Rejected), SpacesRequestError::Stale));
}

// Use a dedicated read. Never restore a page, request a private Work copy,
// or send the historical body as part of a subsequent operation.
impl OrdinaryLocalSpaces {
    fn guest_revision(
        &mut self,
        mut session: GuestSession,
        request: &Value,
        offset: usize,
        next: u64,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale};
        let before = &session.view;
        let page = before["page"]["id"].as_str().ok_or(Rejected)?;
        let head = before["page"]["revision"].as_u64().ok_or(Rejected)?;
        let revision = request["revision"].as_u64().ok_or(Rejected)?;
        let role = before["snapshot"]["self"]["role"].as_str().ok_or(Stale)?;
        if !exact(request, &["operation", "serial", "pageId", "expectedRevision", "revision"])
            || before["snapshot"]["canReadRevision"] != true || !matches!(role, "owner" | "editor")
            || before["conflict"] != false || request["expectedRevision"] != head
            || request["pageId"] != page || revision == 0 || revision >= head || head - revision >= 30
        {
            return Err(Rejected);
        }
        let summary = before["history"].as_array().ok_or(Rejected)?.iter()
            .find(|entry| entry["revision"] == revision).ok_or(Rejected)?;
        let owner = self.source.owner.as_ref().ok_or(Stale)?;
        let saved = owner.saved_guest(&session.digest, &session.id, &session.origin)
            .map_err(|_| Stale)?.ok_or(Stale)?;
        if before["snapshot"]["space"]["id"] != saved.space || before["activeId"] != session.id {
            return Err(Stale);
        }
        let fields = json!({"pageId":page, "expectedRevision":head, "revision":revision});
        let receipt = match guest_transport::request(&saved.origin, &session.peer, &saved.token,
            &saved.space, role, "readRevision", &fields, deadline)
        {
            Ok(value) => Some(value),
            Err(guest_transport::GuestError::Conflict) => None,
            Err(guest_transport::GuestError::Invalid) => return Err(Rejected),
            Err(guest_transport::GuestError::Connectivity(message)) => return Err(SpacesRequestError::GuestConnectivity(message)),
            Err(_) => return Err(Stale),
        };

        // Recheck the pinned peer, saved membership, authors, catalog, head,
        // retained history and content fingerprints after the remote read.
        let GuestPageContent { view, hash, artifact } =
            self.guest_page_content(&session, Some(page), offset, next, deadline)
                .map_err(revision_recheck_error)?;
        let mut prior = Value::Null;
        if view["page"] == before["page"] && view["history"] == before["history"] {
            let reply = receipt.ok_or(Stale)?;
            if !exact(&reply, &["spaceId", "self", "expectedRevision", "summary", "prior"])
                || view["snapshot"]["canReadRevision"] != true
                || reply["self"] != view["snapshot"]["self"] || reply["spaceId"] != saved.space
                || reply["expectedRevision"] != head || &reply["summary"] != summary
            {
                return Err(Stale);
            }
            let raw = &reply["prior"];
            if raw["pageId"] != page || raw["revision"] != revision || raw["title"] != summary["title"] {
                return Err(Stale);
            }
            let (field, body) = match raw["type"].as_str() {
                Some("note") if exact(raw, &["pageId", "revision", "title", "type", "body"]) =>
                    ("body", Value::String(notes::text(&raw["body"], 100_000, true).map_err(|_| Stale)?.to_owned())),
                Some("artifact") if exact(raw, &["pageId", "revision", "title", "type", "artifact"]) =>
                    ("artifact", super::listener::validated_artifact(&raw["artifact"]).map_err(|_| Stale)?),
                _ => return Err(Stale),
            };
            let fingerprint = work_sha(&json!([raw["type"], raw["title"], body])).ok_or(Stale)?;
            if session.known(&raw["pageId"], &raw["revision"]).is_some_and(|old| old != &fingerprint) {
                return Err(Stale);
            }
            session.versions.insert((page.to_owned(), revision), fingerprint);
            prior = json!({"pageId":page,"revision":revision,"title":raw["title"],"type":raw["type"]});
            prior[field] = body;
        }
        if Instant::now() >= deadline { return Err(Stale); }
        // On a concurrent save only the updated page is returned. The caller
        // must select a revision from its new history before trying again.
        let artifact = artifact.filter(|_| !prior.is_null());
        let reply = json!({"view":view, "prior":prior, "artifact":artifact});
        if serde_json::to_vec(&reply).map_err(|_| Rejected)?.len() > 2 * 1024 * 1024 {
            return Err(Rejected);
        }
        session.record(&view, hash);
        session.view = view;
        session.reviewed_people = None;
        self.guest_session = Some(session);
        Ok(reply)
    }
}
