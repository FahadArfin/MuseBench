use super::{guest_join,guest_projection,guest_transport};
include!("ordinary_spaces_guest_reconcile.rs");
include!("ordinary_spaces_guest_revision.rs");
#[derive(Clone)]
struct GuestSession {
    reviewed_people: Option<(u64, Value)>,
    id: String,
    digest: String,
    origin: String,
    view: Value,
    peer: std::sync::Arc<super::peer::Peer>,
    // Content fingerprints are private to this authenticated peer, not
    // persisted in the membership or exposed by the metadata-only view.
    versions: std::collections::BTreeMap<(String, u64), String>,
}

impl GuestSession {
    fn known(&self, id: &Value, revision: &Value) -> Option<&String> {
        self.versions.get(&(id.as_str()?.to_owned(), revision.as_u64()?))
    }

    fn fingerprint(&self, view: &Value, artifact: Option<&Value>) -> Option<String> {
        let page = &view["page"];
        let body = match page["type"].as_str()? {
            "artifact" => artifact?,
            "note" => page.get("body")?,
            _ => return None,
        };
        // The author and timestamp are deliberately excluded. A restore
        // appends a new revision under the restoring member's identity.
        let hash = work_sha(&json!([page["type"], page["title"], body]))?;
        if self.known(&page["id"], &page["revision"]).is_some_and(|old| old != &hash) {
            return None;
        }
        Some(hash)
    }

    fn record(&mut self, view: &Value, hash: Option<String>) {
        // Bound by the host contract (100 pages with 30 revisions each).
        let pages = view["snapshot"]["pages"].as_array().map(Vec::as_slice).unwrap_or_default();
        self.versions.retain(|(id, revision), _| {
            pages.iter().find(|row| row["id"].as_str() == Some(id.as_str()))
                .and_then(|row| row["revision"].as_u64())
                .is_some_and(|head| head >= *revision && head - *revision < 30)
        });
        if let (Some(id), Some(revision), Some(hash)) = (
            view["page"]["id"].as_str(), view["page"]["revision"].as_u64(), hash,
        ) {
            self.versions.insert((id.to_owned(), revision), hash);
        }
    }
}
struct GuestReconnect { id:String, digest:String, origin:String, serial:u64, review:String, peer:std::sync::Arc<super::peer::Peer> }
fn fenced_guest_identity_matches(prior: &Value, raw: &Value, saved_space: &str) -> bool {
    raw["self"] == prior["self"] && raw["space"]["id"] == saved_space
        && raw["space"]["id"] == prior["space"]["id"]
        && raw["space"]["createdAt"] == prior["space"]["createdAt"]
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn fenced_guest_recovery_requires_original_identity_and_role() {
    let prior = json!({"space":{"id":"room","createdAt":"created"},"self":{"id":"member","joinedAt":"joined","role":"editor"}});
    assert!(fenced_guest_identity_matches(&prior, &prior, "room"));
    for (path, value) in [("/self/role", json!("viewer")), ("/self/joinedAt", json!("later")),
        ("/self/id", json!("other")), ("/space/createdAt", json!("later")), ("/space/id", json!("other"))] {
        let mut changed = prior.clone(); *changed.pointer_mut(path).unwrap() = value;
        assert!(!fenced_guest_identity_matches(&prior, &changed, "room"));
    }
    assert!(!fenced_guest_identity_matches(&prior, &prior, "other"));
}
fn confirmed_guest_denial(error:&guest_transport::GuestError)->bool {
    matches!(error,guest_transport::GuestError::Denied)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_revocation_cleanup_never_treats_network_or_conflict_as_denial() {
    use guest_transport::GuestError;
    assert!(confirmed_guest_denial(&GuestError::Denied));
    assert!(!confirmed_guest_denial(&GuestError::Conflict));
    assert!(!confirmed_guest_denial(&GuestError::Unavailable));
    assert!(!confirmed_guest_denial(&GuestError::Connectivity("offline")));
}

fn guest_draft_fingerprint(saved:&super::guest_access::SavedGuest)->String {
    let mut hash=Sha256::new();
    for value in ["MuseBench/SpacesGuestDraftGrant/v1",saved.membership.as_str(),saved.origin.as_str(),saved.space.as_str(),saved.token.expose_for_protected_publication()] {
        hash.update((value.len() as u64).to_le_bytes()); hash.update(value.as_bytes());
    }
    hex(&hash.finalize())
}

// A new note exists only in the desktop editor: starting it does not change
// the actor's last opened page. Existing pages still require an exact match.
fn guest_draft_page_matches(view: &Value, key: &SpacesDraftKey) -> bool {
    match (&key.page, key.revision) {
        (None, None) => matches!(key.role.as_str(), "owner" | "editor"),
        (Some(page), Some(revision)) => view["page"]["id"].as_str() == Some(page.as_str())
            && view["page"]["revision"].as_u64() == Some(revision),
        _ => false,
    }
}

// A retained history entry is evidence only for the exact currently opened
// page and head under an editor's unchanged membership. Historical content
// never becomes a new page or write authority through this check.
fn earlier_guest_revision_visible(before:&Value, fresh:&Value, key:&SpacesDraftKey, revision:u64) -> bool {
    let (Some(page), Some(head)) = (&key.page, key.revision) else {return false;};
    matches!(key.role.as_str(), "owner" | "editor") && revision > 0 && revision < head
        && head - revision < 30 && guest_draft_page_matches(before,key)
        && guest_draft_page_matches(fresh,key) && before["conflict"] == false && fresh["conflict"] == false
        && before["page"]["id"] == page.as_str() && before["page"] == fresh["page"]
        && before["history"] == fresh["history"] && fresh["snapshot"]["canReadRevision"] == true
        && fresh["history"].as_array().is_some_and(|entries|
            entries.iter().filter(|entry| entry["revision"] == revision).count() == 1)
}

fn earlier_guest_reply_hash(reply:&Value, fresh:&Value, space:&str, page:&str, head:u64,
    revision:u64, summary:&Value) -> Option<String> {
    if !exact(reply,&["spaceId","self","expectedRevision","summary","prior"])
        || reply["spaceId"]!=space || reply["self"]!=fresh["snapshot"]["self"]
        || reply["expectedRevision"]!=head || &reply["summary"]!=summary {return None;}
    let prior=&reply["prior"];
    if prior["pageId"]!=page || prior["revision"]!=revision || prior["title"]!=summary["title"] {return None;}
    let body=match prior["type"].as_str() {
        Some("note") if exact(prior,&["pageId","revision","title","type","body"]) =>
            Value::String(notes::text(&prior["body"],100_000,true).ok()?.to_owned()),
        Some("artifact") if exact(prior,&["pageId","revision","title","type","artifact"]) =>
            super::listener::validated_artifact(&prior["artifact"]).ok()?,
        _=>return None,
    };
    work_sha(&json!([prior["type"],prior["title"],body]))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn earlier_guest_revision_requires_current_page_and_retained_history() {
    let key=SpacesDraftKey {membership:"m".into(),room:"r".into(),member:"u".into(),
        created_at:"created".into(),joined_at:"joined".into(),role:"editor".into(),
        page:Some("p".into()),revision:Some(4),guest_grant:None};
    let view=json!({"page":{"id":"p","revision":4},"conflict":false,
        "snapshot":{"canReadRevision":true},"history":[{"revision":4},{"revision":3},{"revision":2}]});
    assert!(earlier_guest_revision_visible(&view,&view,&key,3));
    assert!(!earlier_guest_revision_visible(&view,&view,&key,4));
    assert!(!earlier_guest_revision_visible(&view,&view,&key,1));
    let mut changed=view.clone();changed["page"]["revision"]=5.into();
    assert!(!earlier_guest_revision_visible(&view,&changed,&key,3));
    let mut changed=view.clone();changed["snapshot"]["canReadRevision"]=false.into();
    assert!(!earlier_guest_revision_visible(&view,&changed,&key,3));
    let mut changed=view.clone();changed["history"].as_array_mut().unwrap().pop();
    assert!(!earlier_guest_revision_visible(&view,&changed,&key,3));
    let mut downgraded=key.clone();downgraded.role="commenter".into();
    assert!(!earlier_guest_revision_visible(&view,&view,&downgraded,3));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn earlier_guest_revision_reply_requires_exact_member_and_summary() {
    let self_row=json!({"id":"member","role":"editor"});
    let fresh=json!({"snapshot":{"self":self_row}});
    let summary=json!({"revision":2,"title":"Earlier","by":"Member","at":"date"});
    let reply=json!({"spaceId":"space","self":self_row,"expectedRevision":4,"summary":summary,
        "prior":{"pageId":"page","revision":2,"title":"Earlier","type":"note","body":"private"}});
    assert!(earlier_guest_reply_hash(&reply,&fresh,"space","page",4,2,&summary).is_some());
    for (path,value) in [("/self/id",json!("other")),("/expectedRevision",json!(5)),
        ("/prior/pageId",json!("other")),("/prior/revision",json!(3)),("/prior/title",json!("other")),
        ("/prior/body",json!({"kind":"contentRef"}))] {
        let mut changed=reply.clone();*changed.pointer_mut(path).unwrap()=value;
        assert!(earlier_guest_reply_hash(&changed,&fresh,"space","page",4,2,&summary).is_none());
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn new_guest_note_recovery_does_not_require_actor_page_to_be_empty() {
    let view = json!({"page":{"id":"old-page","revision":3}});
    let mut key = SpacesDraftKey { membership:"m".into(), room:"r".into(), member:"u".into(),
        created_at:"created".into(), joined_at:"joined".into(), role:"editor".into(),
        page:None, revision:None, guest_grant:None };
    assert!(guest_draft_page_matches(&view, &key));
    key.role = "commenter".into();
    assert!(!guest_draft_page_matches(&view, &key));
    key.role = "editor".into(); key.page = Some("old-page".into()); key.revision = Some(3);
    assert!(guest_draft_page_matches(&view, &key));
    key.revision = Some(4); assert!(!guest_draft_page_matches(&view, &key));
    key.revision = None; assert!(!guest_draft_page_matches(&view, &key));
    key.page = None; key.revision = Some(3); assert!(!guest_draft_page_matches(&view, &key));
}

// A network reply alone cannot establish that the locally saved grant
// survived the read. Never expose its result when the final proof fails.
fn finish_guest_access_check<T>(directory:Option<T>, recheck:impl FnOnce()->bool)->Option<T> {
    let directory=directory?;
    recheck().then_some(directory)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_access_reply_requires_final_grant_recheck() {
    let called=std::cell::Cell::new(false);
    assert!(finish_guest_access_check(Some("directory"),||{called.set(true);false}).is_none());
    assert!(called.get());
    assert_eq!(finish_guest_access_check(Some("directory"),||true),Some("directory"));
    assert_eq!(finish_guest_access_check::<&str>(None,||panic!("no reply")),None);
}

// JSON-facing serials must remain exactly representable and advance before any
// join or selection can publish a change.
fn next_guest_serial(serial: u64) -> Result<u64, SpacesRequestError> {
    serial.checked_add(1).filter(|next| *next <= 9_007_199_254_740_991)
        .ok_or(SpacesRequestError::Stale)
}

// Projection pages support offsets below 200 only. Validate before narrowing so
// a large caller-supplied u64 cannot wrap into a valid page on 32-bit targets.
fn guest_page_offset(value: &Value) -> Result<usize, SpacesRequestError> {
    let offset = value.as_u64().filter(|offset| *offset < 200)
        .ok_or(SpacesRequestError::Rejected)?;
    usize::try_from(offset).map_err(|_| SpacesRequestError::Rejected)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_serial_and_page_offset_bounds() {
    assert_eq!(next_guest_serial(0).ok(), Some(1));
    assert_eq!(next_guest_serial(9_007_199_254_740_990).ok(), Some(9_007_199_254_740_991));
    assert!(next_guest_serial(9_007_199_254_740_991).is_err());
    assert!(next_guest_serial(u64::MAX).is_err());
    assert_eq!(guest_page_offset(&json!(195)).ok(), Some(195));
    assert!(guest_page_offset(&json!(200)).is_err());
    assert!(guest_page_offset(&json!(u64::MAX)).is_err());
}

impl OrdinaryLocalSpaces {
    // The fingerprint stays inside the protected store. It is never returned
    // to desktop code, and does not contain the saved credential itself.
    fn verified_guest_draft_grant(&self, key:&SpacesDraftKey, require_note:bool, deadline:Instant) -> Result<String,SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale};
        if key.guest_grant.is_some() || Instant::now()>=deadline {return Err(Stale);}
        let session=if self.fenced {self.fenced_guest.as_ref()} else {self.guest_session.as_ref()}.ok_or(Stale)?;
        if session.id!=key.membership || session.view["activeId"]!=key.membership
            || session.view["snapshot"]["space"]["id"]!=key.room
            || session.view["snapshot"]["space"]["createdAt"]!=key.created_at
            || session.view["snapshot"]["self"]["id"]!=key.member
            || session.view["snapshot"]["self"]["joinedAt"]!=key.joined_at
            || session.view["snapshot"]["self"]["role"]!=key.role
            || !guest_draft_page_matches(&session.view,key) {return Err(Stale);}
        self.source.check().map_err(|_|Stale)?;
        let owner=self.source.owner.as_ref().ok_or(Stale)?;
        let saved=owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        let raw=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,"viewer","read",&json!({}),deadline)
            .map_err(guest_transport::GuestError::read_error)?;
        if !fenced_guest_identity_matches(&session.view["snapshot"],&raw,&saved.space) {return Err(Stale);}
        guest_projection::people(&raw).ok_or(Rejected)?;
        if let (Some(page),Some(revision))=(&key.page,key.revision) {
            if !raw["pages"].as_array().is_some_and(|rows|rows.iter().any(|row|
                row["id"]==page.as_str() && row["revision"]==revision
                    && if require_note {row["type"]=="note"} else {matches!(row["type"].as_str(),Some("note"|"artifact"))})) {return Err(Stale);}
        } else if key.page.is_some() || key.revision.is_some() {return Err(Stale);}
        let fingerprint=guest_draft_fingerprint(&saved);
        owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        self.source.check().map_err(|_|Stale)?;
        if Instant::now()>=deadline {return Err(Stale);}
        Ok(fingerprint)
    }

    fn verify_earlier_guest_draft(&self, key:&SpacesDraftKey, revision:u64, fingerprint:&str, deadline:Instant) -> Result<(),SpacesRequestError> {
        use SpacesRequestError::Stale;
        if self.verified_guest_draft_grant(key,false,deadline)? != fingerprint {return Err(Stale);}
        let session=if self.fenced {self.fenced_guest.as_ref()} else {self.guest_session.as_ref()}.ok_or(Stale)?;
        let page=key.page.as_deref().ok_or(Stale)?;
        let head=key.revision.ok_or(Stale)?;
        let serial=session.view["serial"].as_u64().ok_or(Stale)?;
        let before=&session.view;
        let fresh=self.guest_page_content(session,Some(page),0,serial,deadline)?.view;
        if !earlier_guest_revision_visible(before,&fresh,key,revision) {return Err(Stale);}
        let summary=fresh["history"].as_array().ok_or(Stale)?.iter()
            .find(|entry|entry["revision"]==revision).ok_or(Stale)?;
        let saved=self.source.owner.as_ref().ok_or(Stale)?
            .saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        if guest_draft_fingerprint(&saved)!=fingerprint {return Err(Stale);}
        let reply=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,&key.role,
            "readRevision",&json!({"pageId":page,"expectedRevision":head,"revision":revision}),deadline)
            .map_err(guest_transport::GuestError::read_error)?;
        let prior=&reply["prior"];
        let hash=earlier_guest_reply_hash(&reply,&fresh,&saved.space,page,head,revision,summary).ok_or(Stale)?;
        if session.known(&prior["pageId"],&prior["revision"]).is_some_and(|old|old!=&hash) {return Err(Stale);}
        let after=self.guest_page_content(session,Some(page),0,serial,deadline)?.view;
        if !earlier_guest_revision_visible(before,&after,key,revision)
            || self.verified_guest_draft_grant(key,false,deadline)? != fingerprint
            || Instant::now()>=deadline {return Err(Stale);}
        Ok(())
    }

    /// Review metadata only. Tokens are private to this exact saved grant,
    /// page, current head and protected recovery-store observation.
    pub fn review_earlier_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,key:&SpacesDraftKey,offset:usize,deadline:Instant)
        -> Result<(Vec<(u64,usize,usize,String)>,usize),SpacesRequestError> {
        use SpacesRequestError::Stale;
        let fingerprint=self.verified_guest_draft_grant(key,false,deadline)?;
        let mut protected=key.clone();protected.guest_grant=Some(fingerprint.clone());
        let profile=self.source.roots.profile.clone();
        recovery.guest_review_earlier(&profile,&protected,offset,|revision|
            self.verify_earlier_guest_draft(key,revision,&fingerprint,deadline)
                .map_err(|_|"Guest history could not be verified."), ||
            self.verified_guest_draft_grant(key,false,deadline)
                .ok().filter(|value|value==&fingerprint).map(|_|())
                .ok_or("Guest access could not be verified."))
            .map_err(|_|Stale)
    }

    /// Return an explicit local copy only after the exact review is rechecked.
    pub fn copy_earlier_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,key:&SpacesDraftKey,
        revision:u64,token:&str,deadline:Instant)->Result<Vec<SpacesDraftRecord>,SpacesRequestError> {
        use SpacesRequestError::Stale;
        let fingerprint=self.verified_guest_draft_grant(key,false,deadline)?;
        let mut protected=key.clone();protected.guest_grant=Some(fingerprint.clone());
        let profile=self.source.roots.profile.clone();
        let mut records=recovery.guest_copy_earlier(&profile,&protected,revision,token,|revision|
            self.verify_earlier_guest_draft(key,revision,&fingerprint,deadline)
                .map_err(|_|"Guest history could not be verified."))
            .map_err(|_|Stale)?;
        for record in &mut records {record.key.guest_grant=None;}
        Ok(records)
    }

    pub fn checkpoint_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,records:&[SpacesDraftRecord],deadline:Instant)->Result<super::GuestCheckpoint,SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale};
        let first=records.first().ok_or(Rejected)?;
        if records.iter().any(|r|r.key!=first.key || r.key.guest_grant.is_some()
            || match &r.content {SpacesDraftContent::Note{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"),
                SpacesDraftContent::Comment{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"|"commenter")}) {return Err(Rejected);}
        let key=first.key.clone(); let require_note=records.iter().any(|r|matches!(&r.content,SpacesDraftContent::Note{..}));
        let fingerprint=self.verified_guest_draft_grant(&key,require_note,deadline)?;
        let mut protected=records.to_vec(); for record in &mut protected {record.key.guest_grant=Some(fingerprint.clone());}
        let profile=self.source.roots.profile.clone();
        recovery.guest_checkpoint(&profile,&protected,|| self.verified_guest_draft_grant(&key,require_note,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest access could not be verified."))
            .map_err(|_|Stale)
    }
    pub fn review_guest_draft_replacement(&mut self,recovery:&mut SpacesDraftRecovery,records:&[SpacesDraftRecord],deadline:Instant)->Result<String,SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale};
        let first=records.first().ok_or(Rejected)?;
        if records.iter().any(|r|r.key!=first.key || r.key.guest_grant.is_some()
            || match &r.content {SpacesDraftContent::Note{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"),
                SpacesDraftContent::Comment{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"|"commenter")}) {return Err(Rejected);}
        let key=first.key.clone(); let require_note=records.iter().any(|r|matches!(&r.content,SpacesDraftContent::Note{..}));
        let fingerprint=self.verified_guest_draft_grant(&key,require_note,deadline)?;
        let mut protected=records.to_vec(); for record in &mut protected {record.key.guest_grant=Some(fingerprint.clone());}
        let profile=self.source.roots.profile.clone();
        recovery.guest_review_replacement(&profile,&protected,|| self.verified_guest_draft_grant(&key,require_note,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest access could not be verified."))
            .map_err(|_|Stale)
    }
    pub fn replace_reviewed_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,token:&str,records:&[SpacesDraftRecord],deadline:Instant)->Result<(),SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale};
        let first=records.first().ok_or(Rejected)?;
        if records.iter().any(|r|r.key!=first.key || r.key.guest_grant.is_some()
            || match &r.content {SpacesDraftContent::Note{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"),
                SpacesDraftContent::Comment{..}=>!matches!(r.key.role.as_str(),"owner"|"editor"|"commenter")}) {return Err(Rejected);}
        let key=first.key.clone(); let require_note=records.iter().any(|r|matches!(&r.content,SpacesDraftContent::Note{..}));
        let fingerprint=self.verified_guest_draft_grant(&key,require_note,deadline)?;
        let mut protected=records.to_vec(); for record in &mut protected {record.key.guest_grant=Some(fingerprint.clone());}
        let profile=self.source.roots.profile.clone();
        recovery.guest_replace_reviewed(&profile,token,&protected,|| self.verified_guest_draft_grant(&key,require_note,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest access could not be verified."))
            .map_err(|error|if error=="Protected guest replacement outcome is uncertain." {SpacesRequestError::UnknownOutcome} else {Stale})
    }

    pub fn restore_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,key:&SpacesDraftKey,deadline:Instant)->Result<Vec<SpacesDraftRecord>,SpacesRequestError> {
        use SpacesRequestError::Stale;
        let fingerprint=self.verified_guest_draft_grant(key,false,deadline)?;
        let mut protected=key.clone(); protected.guest_grant=Some(fingerprint.clone());
        let profile=self.source.roots.profile.clone();
        let mut records=recovery.guest_restore(&profile,&protected,|| self.verified_guest_draft_grant(key,false,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest access could not be verified."))
            .map_err(|_|Stale)?;
        if records.iter().any(|r|matches!(&r.content,SpacesDraftContent::Note{..}))
            && self.verified_guest_draft_grant(key,true,deadline)? != fingerprint {return Err(Stale);}
        for record in &mut records {record.key.guest_grant=None;} Ok(records)
    }
    pub fn discard_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,key:&SpacesDraftKey,deadline:Instant)->Result<(),SpacesRequestError> {
        use SpacesRequestError::Stale;
        let fingerprint=self.verified_guest_draft_grant(key,false,deadline)?;
        let mut protected=key.clone(); protected.guest_grant=Some(fingerprint.clone());
        let profile=self.source.roots.profile.clone();
        recovery.guest_discard(&profile,&protected,|| self.verified_guest_draft_grant(key,false,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest access could not be verified."))
            .map_err(|_|Stale)
    }

    fn denied_guest_draft_grant(&self,key:&SpacesDraftKey,deadline:Instant)->Result<String,SpacesRequestError> {
        use SpacesRequestError::Stale;
        if key.guest_grant.is_some() || Instant::now()>=deadline{return Err(Stale);}
        let session=if self.fenced {self.fenced_guest.as_ref()} else {self.guest_session.as_ref()}.ok_or(Stale)?;
        if session.id!=key.membership || session.view["activeId"]!=key.membership
            || session.view["snapshot"]["space"]["id"]!=key.room
            || session.view["snapshot"]["space"]["createdAt"]!=key.created_at
            || session.view["snapshot"]["self"]["id"]!=key.member
            || session.view["snapshot"]["self"]["joinedAt"]!=key.joined_at
            || session.view["snapshot"]["self"]["role"]!=key.role {return Err(Stale);}
        self.source.check().map_err(|_|Stale)?;
        let owner=self.source.owner.as_ref().ok_or(Stale)?;
        let saved=owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        match guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,"viewer","read",&json!({}),deadline) {
            Err(error) if confirmed_guest_denial(&error)=>(),
            Err(other)=>return Err(other.read_error()),
            Ok(_)=>return Err(Stale),
        }
        let fingerprint=guest_draft_fingerprint(&saved);
        owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        self.source.check().map_err(|_|Stale)?;
        if Instant::now()>=deadline{return Err(Stale);} Ok(fingerprint)
    }

    /// Delete only records for the exact saved grant after a definite denial.
    /// Network errors and ambiguous responses leave protected copies intact.
    pub fn clear_revoked_guest_drafts(&mut self,recovery:&mut SpacesDraftRecovery,key:&SpacesDraftKey,deadline:Instant)->Result<bool,SpacesRequestError> {
        use SpacesRequestError::Stale;
        let fingerprint=self.denied_guest_draft_grant(key,deadline)?;
        let profile=self.source.roots.profile.clone();
        recovery.guest_clear_revoked(&profile,&key.membership,&fingerprint,|| self.denied_guest_draft_grant(key,deadline)
            .ok().filter(|value|value==&fingerprint).map(|_|()).ok_or("Guest denial could not be verified."))
            .map_err(|_|Stale)
    }

    /// Read-only proof for a retained guest draft after an unknown outcome.
    /// This never changes the fence, session view, serial, or write authority.
    pub fn check_fenced_guest_access(
        &mut self, membership: &str, serial: u64, deadline: Instant,
    ) -> Result<bool, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale};
        if !self.fenced || Instant::now() >= deadline { return Err(Stale); }
        let session = self.fenced_guest.as_ref().ok_or(Stale)?;
        if session.id != membership || session.view["activeId"] != membership
            || session.view["serial"] != serial { return Err(Stale); }
        self.source.check().map_err(|_| Stale)?;
        let saved = self.source.owner.as_ref().ok_or(Stale)?
            .saved_guest(&session.digest, membership, &session.origin)
            .map_err(|_| Stale)?.ok_or(Stale)?;
        let raw = guest_transport::request(&saved.origin, &session.peer, &saved.token,
            &saved.space, "viewer", "read", &json!({}), deadline)
            .map_err(guest_transport::GuestError::read_error)?;
        let prior = &session.view["snapshot"];
        if !fenced_guest_identity_matches(prior, &raw, &saved.space) { return Err(Stale); }
        guest_projection::people(&raw).ok_or(Rejected)?;
        self.source.check().map_err(|_| Stale)?;
        self.source.owner.as_ref().ok_or(Stale)?
            .saved_guest(&session.digest, membership, &session.origin)
            .map_err(|_| Stale)?.ok_or(Stale)?;
        if Instant::now() >= deadline { return Err(Stale); }
        Ok(true)
    }

    /// Recheck a guest grant while the editor, invitation or Work preview
    /// prevents a regular refresh. Use the existing read-only host operation
    /// without replacing the current page, consuming a review or advancing
    /// the serial that an unsent draft is based on.
    pub fn check_guest_access(
        &mut self, membership: &str, serial: u64, deadline: Instant,
    ) -> Result<bool, SpacesRequestError> {
        use SpacesRequestError::{Stale, UnknownOutcome};
        if self.fenced { return Err(UnknownOutcome); }
        let session = self.guest_session.as_ref().ok_or(Stale)?;
        if session.id != membership || session.view["activeId"] != membership
            || session.view["serial"] != serial
        {
            return Err(Stale);
        }
        let mut connectivity = None;
        let directory = (|| {
            let saved = self.source.owner.as_ref()?.saved_guest(
                &session.digest, membership, &session.origin,
            ).ok()??;
            let raw = match guest_transport::request(&saved.origin, &session.peer, &saved.token,
                &saved.space, "viewer", "read", &json!({}), deadline) {
                Ok(raw) => raw,
                Err(guest_transport::GuestError::Connectivity(message)) => {
                    connectivity = Some(message);
                    return None;
                }
                Err(_) => return None,
            };
            let prior = &session.view["snapshot"];
            if raw["self"] != prior["self"] || raw["space"]["id"] != saved.space
                || raw["space"]["id"] != prior["space"]["id"]
                || raw["space"]["createdAt"] != prior["space"]["createdAt"]
            {
                return None;
            }
            guest_projection::people(&raw)
        })();
        let directory = finish_guest_access_check(directory, || {
            Instant::now() < deadline && self.source.check().is_ok()
                && self.source.owner.as_ref().is_some_and(|owner|
                    owner.saved_guest(&session.digest,membership,&session.origin).is_ok_and(|saved|saved.is_some()))
                && self.source.check().is_ok() && Instant::now() < deadline
        });
        let Some(directory) = directory else {
            self.guest_session = None;
            self.guest_reconnect = None;
            self.guest_join_review = None;
            self.work_transfer = Default::default();
            self.library = SpacesLibrary::Cold;
            return Err(connectivity.map_or(Stale, SpacesRequestError::GuestConnectivity));
        };
        if session.reviewed_people.as_ref().is_some_and(|(s, people)| *s != serial || people != &directory) {
            self.guest_session.as_mut().ok_or(Stale)?.reviewed_people = None;
            return Ok(false);
        }
        Ok(true)
    }
    fn guest_serial(&self)->Result<u64,SpacesRequestError> {
        if let Some(session)=&self.guest_session {return session.view["serial"].as_u64().ok_or(SpacesRequestError::Rejected)}
        match &self.library {
            SpacesLibrary::Reviewed(_)=>Ok(0),
            SpacesLibrary::Snapshot{state,..}=>state["serial"].as_u64().ok_or(SpacesRequestError::Rejected),
            _=>Err(SpacesRequestError::Stale),
        }
    }
    fn guest_review_view(&self)->Result<Value,SpacesRequestError> {
        if let Some(session)=&self.guest_session {return Ok(session.view.clone())}
        if let SpacesLibrary::Snapshot{state,..}=&self.library {return Ok(state.clone())}
        self.guest_library()
    }
    fn guest_library(&self)->Result<Value,SpacesRequestError> {
        self.source.spaces_cold_library().map_err(|_|SpacesRequestError::Stale)?.map(|(_,v)|v).ok_or(SpacesRequestError::Stale)
    }
    fn guest_read(&self, session:&GuestSession, page:Option<&str>, offset:usize, serial:u64, deadline:Instant)->Result<Value,SpacesRequestError> {
        self.guest_read_checked(session, page, offset, serial, deadline).map(|(view, _)| view)
    }
    fn guest_read_checked(
        &self, session: &GuestSession, page: Option<&str>, offset: usize, serial: u64, deadline: Instant,
    ) -> Result<(Value, Option<String>), SpacesRequestError> {
        self.guest_page_content(session, page, offset, serial, deadline)
            .map(|read| (read.view, read.hash))
    }
    fn guest_page_content(
        &self, session: &GuestSession, page: Option<&str>, offset: usize, serial: u64, deadline: Instant,
    ) -> Result<GuestPageContent, SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale};
        let owner=self.source.owner.as_ref().ok_or(Stale)?;
        let saved=owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        let read=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,"viewer","read",&json!({}),deadline).map_err(guest_transport::GuestError::read_error)?;
        if read["space"]["id"] != saved.space
            || !session.view.is_null() && (session.view["activeId"] != session.id
                || read["self"] != session.view["snapshot"]["self"]
                || read["space"]["createdAt"] != session.view["snapshot"]["space"]["createdAt"])
        {
            return Err(Stale);
        }
        let role=read["self"]["role"].as_str().ok_or(Rejected)?;
        let detail=if let Some(id)=page {
            if !read["pages"].as_array().is_some_and(|v|v.iter().any(|p|p["id"]==id && matches!(p["type"].as_str(),Some("note"|"artifact")))) {return Err(Stale)}
            let raw=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,role,"page",&json!({"pageId":id}),deadline).map_err(guest_transport::GuestError::read_error)?;
            if raw["page"]["id"] != id {return Err(Stale);}
            Some(raw)
        } else {None};
        let view = guest_projection::view(&self.guest_library()?, &session.id, &saved.space,
            &read, detail.as_ref(), offset, serial).ok_or(Rejected)?;
        if !session.view.is_null() && !guest_projection::continues(&session.view, &view) {
            return Err(Stale);
        }
        let artifact = if view["page"]["type"] == "artifact" {
            let raw = detail.as_ref().ok_or(Rejected)?;
            Some(super::listener::validated_artifact(&raw["page"]["artifact"]).map_err(|_| Rejected)?)
        } else { None };
        let hash = if detail.is_some() {
            Some(session.fingerprint(&view, artifact.as_ref()).ok_or(Stale)?)
        } else { None };
        Ok(GuestPageContent { view, hash, artifact })
    }
    fn persist_reviewed_guest(&mut self, session: &mut GuestSession, deadline: Instant) -> Result<(), SpacesPublicationError> {
        let owner = self.source.owner.as_mut().ok_or(SpacesPublicationError::Rejected)?;
        session.digest = owner.select_saved_guest(&session.digest, &session.id, &session.origin, &session.view, deadline)?;
        Ok(())
    }
    fn guest_request(&mut self,p:&Value,deadline:Instant)->Result<Value,SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale,UnknownOutcome};
        let op=p["operation"].as_str().ok_or(Rejected)?;
        if op=="reviewJoin" {
            if !exact(p,&["operation","serial","invitation"]) || self.guest_serial()?!=p["serial"].as_u64().ok_or(Rejected)? {return Err(Rejected)}
            let serial=self.guest_serial()?;let invitation=p["invitation"].as_str().ok_or(Rejected)?;
            self.guest_reconnect=None;
            let review=if let Some(owner)=self.source.owner.as_ref(){owner.review_guest_join(invitation,serial).map_err(|_|Rejected)?}else{guest_join::JoinReview::missing(invitation,serial).map_err(|_|Rejected)?};
            let public=review.public();self.guest_join_review=Some(review);
            let view=self.guest_review_view()?;
            return Ok(json!({"view":view,"join":public}));
        }
        if op=="join" {
            if !exact(p,&["operation","serial","reviewId","displayName"]) {return Err(Rejected)}
            let serial=self.guest_serial()?;if p["serial"]!=serial{return Err(Stale)}
            let next_serial=next_guest_serial(serial)?;
            let review=self.guest_join_review.take().ok_or(Stale)?;let public=review.public();let peer=review.peer();
            if self.source.owner.is_none(){self.source.check().map_err(|_|Stale)?;self.source.owner=Some(OrdinarySpacesOwner::open(self.source.roots.clone()).map_err(|_|Rejected)?);}
            let owner=self.source.owner.as_mut().ok_or(Rejected)?;
            let (id,digest)=owner.join_guest(review,p["reviewId"].as_str().ok_or(Rejected)?,serial,p["displayName"].as_str().ok_or(Rejected)?,deadline, #[cfg(test)] std::mem::take(&mut self.interrupt_join))?;
            let mut session=GuestSession{reviewed_people:None,id,digest,origin:public["origin"].as_str().ok_or(Rejected)?.to_owned(),view:Value::Null,peer,versions:Default::default()};
            session.view=self.guest_read(&session,None,0,next_serial,deadline).map_err(|_|UnknownOutcome)?;
            self.persist_reviewed_guest(&mut session, deadline).map_err(|_| UnknownOutcome)?;
            let view=session.view.clone();self.guest_session=Some(session);return Ok(view);
        }
        if op=="reviewGuest" {
            if !exact(p,&["operation","serial","id"]) || p["serial"]!=self.guest_serial()? {return Err(Rejected)}
            let id=p["id"].as_str().filter(|v|library::uuid(v)).ok_or(Rejected)?;
            let owner=self.source.owner.as_ref().ok_or(Stale)?;
            let review=owner.saved_guest_review(id).map_err(|_|Stale)?.ok_or(Rejected)?;
            let rid=notes::id().map_err(|_|Rejected)?;let serial=self.guest_serial()?;
            let origin=review["origin"].as_str().ok_or(Rejected)?;
            let peer=std::sync::Arc::new(super::peer::Peer::review_origin(origin).map_err(|_|Rejected)?);
            self.guest_reconnect=Some(GuestReconnect{id:id.into(),digest:review["digest"].as_str().ok_or(Rejected)?.into(),origin:origin.into(),serial,review:rid.clone(),peer});
            let view=self.guest_review_view()?;
            return Ok(json!({"view":view,"guest":{"id":id,"spaceId":review["spaceId"],"origin":review["origin"],"peer":self.guest_reconnect.as_ref().ok_or(Rejected)?.peer.label(),"reviewId":rid}}));
        }
        if op=="openGuest" {
            if !exact(p,&["operation","serial","reviewId"]) {return Err(Rejected)}
            let review=self.guest_reconnect.take().ok_or(Stale)?;
            if p["serial"]!=review.serial || p["reviewId"]!=review.review || self.guest_serial()?!=review.serial {return Err(Stale)}
            let next_serial=next_guest_serial(review.serial)?;
            let mut session=GuestSession{reviewed_people:None,id:review.id,digest:review.digest,origin:review.origin,view:Value::Null,peer:review.peer,versions:Default::default()};
            session.view=self.guest_read(&session,None,0,next_serial,deadline)?;
            self.persist_reviewed_guest(&mut session, deadline).map_err(|e|match e {SpacesPublicationError::Rejected=>Stale,SpacesPublicationError::Unknown=>UnknownOutcome})?;
            let view=session.view.clone();self.guest_session=Some(session);return Ok(view);
        }
        if matches!(op,"reviewPeople"|"invite"|"revokeInvite"|"removeMember"){return self.guest_people(p,deadline);}
        if matches!(op, "savePage" | "restorePage" | "comment" | "resolveComment")
            && self.guest_session.as_ref().is_some_and(|s| s.view["conflict"] == true)
        {
            return Err(Rejected);
        }
        // Keep the reviewed session selected after a rejected input. Only
        // verified replies replace it. Stale and uncertain results clear it.
        let mut session=self.guest_session.clone().ok_or(Stale)?;
        let serial=session.view["serial"].as_u64().ok_or(Stale)?;
        if p["serial"]!=serial || serial>=9_007_199_254_740_991{return Err(Stale)}
        let prior_offset = session.view["discussion"]["offset"].as_u64().ok_or(Stale)? as usize;
        if op == "readRevision" {
            return self.guest_revision(session, p, prior_offset, serial + 1, deadline);
        }
        let edit_fields = if matches!(op, "savePage" | "restorePage" | "comment" | "resolveComment") {
            let fields = reviewed_edit_fields(&session.view, p)?;
            let page = session.view["page"]["id"].as_str();
            let (latest, hash) = self.guest_read_checked(&session, page, prior_offset, serial, deadline)?;
            if guest_target_changed(&session.view, &latest, p)? {
                return self.guest_page_conflict(session, latest, hash);
            }
            // Only the working copy advances. A rejected write leaves the last
            // reviewed session intact. Check the receipt against the new count
            // and history even if a peer posted while the editor was open.
            session.reviewed_people = None;
            session.record(&latest, hash);
            session.view = latest;
            Some(fields)
        } else {
            None
        };
        let current = &session.view;
        let prior_page = current["page"]["id"].as_str();
        let owner=self.source.owner.as_ref().ok_or(Stale)?;
        let saved=owner.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        let role=current["snapshot"]["self"]["role"].as_str().ok_or(Stale)?;
        if op=="readArtifact" && exact(p,&["operation","serial","pageId","expectedRevision"]) {
            let id=p["pageId"].as_str().ok_or(Rejected)?;
            let revision=p["expectedRevision"].as_u64().ok_or(Rejected)?;
            if !current["snapshot"]["pages"].as_array().is_some_and(|rows|rows.iter().any(|r|r["id"]==id && r["revision"]==revision && r["type"]=="artifact")){return Err(Stale)}
            let snapshot=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,role,"read",&json!({}),deadline).map_err(guest_transport::GuestError::read_error)?;
            if snapshot["self"] != current["snapshot"]["self"]
                || snapshot["space"]["id"] != saved.space
                || snapshot["space"]["createdAt"] != current["snapshot"]["space"]["createdAt"]
            {return Err(Stale);}
            let raw=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,role,"page",&json!({"pageId":id}),deadline).map_err(guest_transport::GuestError::read_error)?;
            let artifact=guest_projection::artifact(&raw,id,revision).ok_or(Rejected)?;
            let offset=if prior_page == Some(id) {prior_offset} else {0};
            let view=guest_projection::view(&self.guest_library()?,&session.id,&saved.space,&snapshot,Some(&raw),offset,serial+1).ok_or(Stale)?;
            if !guest_projection::continues(current, &view) { return Err(Stale); }
            let hash = session.fingerprint(&view, Some(&artifact)).ok_or(Stale)?;
            session.record(&view, Some(hash));
            session.view=view;
            session.reviewed_people=None;
            let result=json!({"view":session.view,"people":null,"invitation":null,"artifact":artifact,"source":{"id":id,"revision":revision}});
            self.guest_session=Some(session);return Ok(result);
        }
        let mut receipt:Option<Value>=None;
        let (page,offset)=match op {
            "refresh" if exact(p,&["operation","serial"]) => (prior_page.map(str::to_owned),prior_offset),
            "openPage" if exact(p,&["operation","serial","pageId"]) => (Some(p["pageId"].as_str().ok_or(Rejected)?.to_owned()),0),
            "pageComments" if exact(p,&["operation","serial","pageId","offset"]) && p["pageId"].as_str()==prior_page => (prior_page.map(str::to_owned),guest_page_offset(&p["offset"])?),
            "savePage"|"restorePage"|"comment"|"resolveComment" => {
                let fields = edit_fields.ok_or(Rejected)?;
                let creating = op == "savePage" && p["pageId"].is_null();
                let reply = match guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,role,op,&fields,deadline) {
                    Ok(reply) => reply,
                    Err(guest_transport::GuestError::Conflict) => {
                        let (latest, hash) = self.guest_read_checked(&session, prior_page, prior_offset, serial, deadline)?;
                        if !guest_target_changed(&session.view, &latest, p)? {
                            return Err(Rejected);
                        }
                        return self.guest_page_conflict(session, latest, hash);
                    }
                    Err(guest_transport::GuestError::UnknownOutcome) => return Err(UnknownOutcome),
                    Err(guest_transport::GuestError::Denied) => return Err(Stale),
                    Err(guest_transport::GuestError::Connectivity(message)) => return Err(SpacesRequestError::GuestConnectivity(message)),
                    Err(_) => return Err(Rejected),
                };
                let target=if op=="savePage" && p["pageId"].is_null() {
                    Some(reply["pageId"].as_str().filter(|s|library::uuid(s)).ok_or(UnknownOutcome)?.to_owned())
                } else {prior_page.map(str::to_owned)};
                let offset=if creating {0} else if op=="comment" { current["discussion"]["total"].as_u64().ok_or(Stale)? as usize / 5 * 5 } else {prior_offset};
                receipt=Some(reply);
                (target,offset)
            }
            _=>return Err(Rejected),
        };
        let (updated, hash) = self.guest_read_checked(&session, page.as_deref(), offset, serial + 1, deadline)
            .map_err(|e| if matches!(op, "savePage" | "restorePage" | "comment" | "resolveComment") { UnknownOutcome } else { e })?;
        if let Some(receipt)=receipt.as_ref() {
            if !guest_projection::accepted(op,p,&session.view,receipt,&updated) {return Err(UnknownOutcome)}
            if op == "restorePage" && session.known(&p["pageId"], &p["revision"])
                .is_some_and(|previous| hash.as_ref() != Some(previous))
            {
                // The host acknowledged a write but the restored bytes do
                // not match the version previously seen. Never replay it.
                return Err(UnknownOutcome);
            }
        }
        session.record(&updated, hash);
        session.view=updated.clone();self.guest_session=Some(session);Ok(updated)
    }
}

impl OrdinaryLocalSpaces {
    fn guest_publish_artifact(&mut self,p:&Value,artifact:&Value,deadline:Instant)->Result<Value,SpacesRequestError> {
        use SpacesRequestError::{Rejected,Stale,UnknownOutcome};
        if !exact(p,&["operation","serial","workId","pageId","expectedRevision"]) || p["operation"]!="publishWork" {return Err(Rejected)}
        let mut session=self.guest_session.clone().ok_or(Stale)?;
        let serial=session.view["serial"].as_u64().filter(|n|*n<9_007_199_254_740_991).ok_or(Stale)?;
        if p["serial"]!=serial {return Err(Stale)}
        let prior_page=session.view["page"]["id"].as_str();
        let offset=session.view["discussion"]["offset"].as_u64().ok_or(Stale)? as usize;
        if self.guest_read(&session,prior_page,offset,serial,deadline)?!=session.view {return Err(Stale)}
        let existing=if p["pageId"].is_null() && p["expectedRevision"].is_null() {None} else {
            let id=p["pageId"].as_str().filter(|s|library::uuid(s)).ok_or(Rejected)?;
            let revision=p["expectedRevision"].as_u64().filter(|v|*v>0 && *v<9_007_199_254_740_991).ok_or(Rejected)?;
            if !session.view["snapshot"]["pages"].as_array().is_some_and(|rows|rows.iter().any(|r|r["id"]==id && r["revision"]==revision)){return Err(Stale)}
            Some((id,revision))
        };
        let saved=self.source.owner.as_ref().ok_or(Stale)?.saved_guest(&session.digest,&session.id,&session.origin).map_err(|_|Stale)?.ok_or(Stale)?;
        let role=session.view["snapshot"]["self"]["role"].as_str().filter(|s|matches!(*s,"owner"|"editor")).ok_or(Rejected)?;
        let expected=super::listener::validated_artifact(artifact).map_err(|_|Rejected)?;
        let receipt=guest_transport::publish_artifact(&saved.origin,&session.peer,&saved.token,&saved.space,role,existing,&expected,deadline).map_err(|e|match e{guest_transport::GuestError::UnknownOutcome=>UnknownOutcome,guest_transport::GuestError::Denied|guest_transport::GuestError::Conflict=>Stale,guest_transport::GuestError::Connectivity(message)=>SpacesRequestError::GuestConnectivity(message),_=>Rejected})?;
        let id=receipt["pageId"].as_str().filter(|s|library::uuid(s)).ok_or(UnknownOutcome)?.to_owned();
        if existing.is_some_and(|(old,_)|old!=id) {return Err(UnknownOutcome)}
        let revision=existing.map_or(1,|(_,v)|v+1);
        let detail=guest_transport::request(&saved.origin,&session.peer,&saved.token,&saved.space,role,"page",&json!({"pageId":id}),deadline).map_err(|_|UnknownOutcome)?;
        let confirmed=guest_projection::artifact(&detail,&id,revision).ok_or(UnknownOutcome)?;
        if confirmed!=expected {return Err(UnknownOutcome)}
        let keep_offset=if prior_page==Some(id.as_str()){offset}else{0};
        let (updated, hash) = self.guest_read_checked(&session, Some(&id), keep_offset, serial+1, deadline)
            .map_err(|_| UnknownOutcome)?;
        if hash.is_none() || hash != session.fingerprint(&updated, Some(&confirmed)) { return Err(UnknownOutcome); }
        if !guest_projection::authored_revision(&session.view, &updated) { return Err(UnknownOutcome); }
        if !updated["snapshot"]["pages"].as_array().is_some_and(|rows|rows.iter().any(|r|r["id"]==id && r["revision"]==revision && r["type"]=="artifact")){return Err(UnknownOutcome)}
        session.record(&updated, hash);
        session.view=updated.clone();self.guest_session=Some(session);
        Ok(json!({"view":updated,"artifact":confirmed,"source":{"id":id,"revision":revision},"people":null,"invitation":null}))
    }
}

include!("ordinary_spaces_guest_people.rs");
