use super::*;
use crate::process::{OrdinaryWorker, ProcessError};
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Debug)]
pub enum SpacesRequestError {
    Rejected,
    GuestConnectivity(&'static str),
    Stale,
    UnknownOutcome,
}

pub enum SpacesLibrary {
    Cold,
    Reviewed(String),
    Snapshot {
        digest: String,
        database: String,
        state: Value,
    },
    RefreshRequired,
    Worker,
}

type Read = Result<Option<(String, Value)>, ProcessError>;
trait SpacesStorage {
    fn native_pages(&self) -> bool { false }
    fn spaces_cold_library(&self) -> Read;
    fn spaces_cold_view(
        &self,
        membership: &str,
        page: Option<&str>,
        offset: usize,
        serial: u64,
        deadline: Instant,
    ) -> Read;
    fn spaces_edit_cold_note(
        &self,
        membership: &str,
        database: &str,
        state: &Value,
        params: &Value,
        deadline: Instant,
    ) -> Result<(String, Value), SpacesPublicationError>;
    fn spaces_switch_local(
        &mut self, membership: &str, review: Option<(&str, &Value)>, target: &str,
        serial: u64, deadline: Instant,
    ) -> Result<Option<SwitchedSpace>, SpacesPublicationError>;
    fn spaces_fence_unknown(&mut self);
}
impl SpacesStorage for OrdinaryWorker {
    fn spaces_cold_library(&self) -> Read {
        self.spaces_cold_library()
    }
    fn spaces_cold_view(
        &self,
        membership: &str,
        page: Option<&str>,
        offset: usize,
        serial: u64,
        deadline: Instant,
    ) -> Read {
        self.spaces_cold_view(membership, page, offset, serial, deadline)
    }
    fn spaces_edit_cold_note(
        &self,
        membership: &str,
        database: &str,
        state: &Value,
        params: &Value,
        deadline: Instant,
    ) -> Result<(String, Value), SpacesPublicationError> {
        self.spaces_edit_cold_note(membership, database, state, params, deadline)
    }
    fn spaces_switch_local(
        &mut self, membership: &str, review: Option<(&str, &Value)>, target: &str,
        serial: u64, deadline: Instant,
    ) -> Result<Option<SwitchedSpace>, SpacesPublicationError> {
        self.spaces_switch_local(membership, review, target, serial, deadline)
    }
    fn spaces_fence_unknown(&mut self) {
        self.spaces_fence_unknown()
    }
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
include!("ordinary_spaces_owner_reconcile.rs");
impl SpacesLibrary {
    pub fn request_full(
        &mut self,
        worker: &mut OrdinaryWorker,
        params: &Value,
        deadline: Instant,
    ) -> Result<Option<Value>, SpacesRequestError> {
        self.try_request(worker, params, deadline)
    }
    fn try_request(
        &mut self,
        storage: &mut impl SpacesStorage,
        params: &Value,
        deadline: Instant,
    ) -> Result<Option<Value>, SpacesRequestError> {
        let op = params["operation"]
            .as_str()
            .ok_or(SpacesRequestError::Rejected)?;
        if Instant::now() >= deadline {
            return Err(SpacesRequestError::Rejected);
        }
        if op == "list" && !exact(params, &["operation"]) {
            return Err(SpacesRequestError::Rejected);
        }
        if op == "list" && matches!(*self, SpacesLibrary::Cold | SpacesLibrary::Reviewed(_)) {
            if let Some((digest, state)) = storage
                .spaces_cold_library()
                .map_err(|_| SpacesRequestError::Rejected)?
            {
                *self = SpacesLibrary::Reviewed(digest);
                return Ok(Some(state));
            }
        }
        if op == "select" && matches!(self, Self::Reviewed(_) | Self::Snapshot { .. }) {
            let target = params["id"].as_str().filter(|s| library::uuid(s)).ok_or(SpacesRequestError::Rejected)?;
            if !exact(params, &["operation", "serial", "id"]) { return Err(SpacesRequestError::Rejected); }
            let (membership, review, current_serial) = match &*self {
                Self::Reviewed(digest) => (digest.as_str(), None, 0),
                Self::Snapshot { digest, database, state } => {
                    if !state["spaces"].as_array().is_some_and(|rows|rows.iter().any(|r|r["id"]==target)){
                        return Err(SpacesRequestError::Rejected);
                    }
                    (digest.as_str(), Some((database.as_str(), state)), state["serial"].as_u64().ok_or(SpacesRequestError::Rejected)?)
                }
                _ => unreachable!(),
            };
            if params["serial"] != current_serial || current_serial >= 9_007_199_254_740_991 {
                return Err(SpacesRequestError::Rejected);
            }
            match storage.spaces_switch_local(membership, review, target, current_serial+1, deadline) {
                Ok(Some(SwitchedSpace { membership, database, state })) => {
                    *self = Self::Snapshot {digest: membership, database, state:state.clone()};
                    return Ok(Some(state));
                }
                Ok(None) => (),
                Err(SpacesPublicationError::Rejected) => {
                    *self = Self::RefreshRequired;
                    return Err(SpacesRequestError::Stale);
                }
                Err(SpacesPublicationError::Unknown) => {
                    storage.spaces_fence_unknown();
                    return Err(SpacesRequestError::UnknownOutcome);
                }
            }
        }
        if let SpacesLibrary::Reviewed(digest) = &*self {
            if op == "refresh" && exact(params, &["operation", "serial"]) && params["serial"] == 0 {
                if let Some((database, state)) = storage
                    .spaces_cold_view(digest, None, 0, 1, deadline)
                    .map_err(|_| SpacesRequestError::Rejected)?
                {
                    if Instant::now() >= deadline {
                        return Err(SpacesRequestError::Rejected);
                    }
                    if serde_json::to_vec(&state).is_ok_and(|bytes| bytes.len() <= 160 * 1024) {
                        *self = SpacesLibrary::Snapshot {
                            digest: digest.clone(),
                            database,
                            state: state.clone(),
                        };
                        return Ok(Some(state));
                    }
                }
            }
        }
        if let SpacesLibrary::Snapshot {
            digest,
            database,
            state,
        } = &*self
        {
            let serial = state["serial"]
                .as_u64()
                .ok_or(SpacesRequestError::Rejected)?;
            if op != "list" && params["serial"] != serial {
                return Err(SpacesRequestError::Rejected);
            }
            if matches!(
                op,
                "savePage" | "restorePage" | "comment" | "resolveComment"
            ) {
                if state["conflict"] == true {
                    return Err(SpacesRequestError::Rejected);
                }
                match storage.spaces_edit_cold_note(digest, database, state, params, deadline) {
                    Ok((updated, view)) => {
                        *self = SpacesLibrary::Snapshot {
                            digest: digest.clone(),
                            database: updated,
                            state: view.clone(),
                        };
                        return Ok(Some(view));
                    }
                    Err(SpacesPublicationError::Rejected) => {
                        if storage.native_pages() {
                            match owner_edit_recovery(storage, digest, database, state, params, deadline) {
                                Ok((updated, latest)) => {
                                    *self = SpacesLibrary::Snapshot {
                                        digest: digest.clone(), database: updated, state: latest.clone(),
                                    };
                                    return Ok(Some(latest));
                                }
                                Err(SpacesRequestError::Rejected) => return Err(SpacesRequestError::Rejected),
                                Err(_) => (),
                            }
                        }
                        *self = SpacesLibrary::RefreshRequired;
                        return Err(SpacesRequestError::Stale);
                    }
                    Err(SpacesPublicationError::Unknown) => {
                        storage.spaces_fence_unknown();
                        return Err(SpacesRequestError::UnknownOutcome);
                    }
                }
            }
            let current_page = state["page"]["id"].as_str();
            let offset = state["discussion"]["offset"]
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or(SpacesRequestError::Rejected)?;
            let next_serial = serial
                .checked_add(1)
                .filter(|n| *n <= 9_007_199_254_740_991)
                .ok_or(SpacesRequestError::Rejected)?;
            let next = match op {
                "openPage" => {
                    let id = params["pageId"]
                        .as_str()
                        .ok_or(SpacesRequestError::Rejected)?;
                    if !exact(params, &["operation", "serial", "pageId"])
                        || !state["snapshot"]["pages"].as_array().is_some_and(|items| {
                            items.iter().any(|p| p["id"] == id && p["type"] == "note")
                        })
                    {
                        return Err(SpacesRequestError::Rejected);
                    }
                    Some((
                        Some(id),
                        if current_page == Some(id) { offset } else { 0 },
                        next_serial,
                    ))
                }
                "pageComments" => {
                    let start = params["offset"]
                        .as_u64()
                        .ok_or(SpacesRequestError::Rejected)?;
                    if !exact(params, &["operation", "serial", "pageId", "offset"])
                        || current_page.is_none()
                        || params["pageId"].as_str() != current_page
                        || start % 5 != 0
                        || !state["discussion"]["total"]
                            .as_u64()
                            .is_some_and(|n| start < n)
                    {
                        return Err(SpacesRequestError::Rejected);
                    }
                    Some((current_page, start as usize, next_serial))
                }
                "refresh" if exact(params, &["operation", "serial"]) => {
                    Some((current_page, offset, next_serial))
                }
                "list" => Some((current_page, offset, serial)),
                _ => None,
            };
            let (page, start, revision) = next.unwrap_or((current_page, offset, serial));
            let read = storage
                .spaces_cold_view(digest, page, start, revision, deadline)
                .map_err(|_| SpacesRequestError::Rejected)?;
            if Instant::now() >= deadline {
                return Err(SpacesRequestError::Rejected);
            }
            if let Some((fingerprint, result)) = read.as_ref() {
                if !storage.native_pages() && result["page"]["type"] == "artifact" {
                    *self = SpacesLibrary::RefreshRequired;
                    return Err(SpacesRequestError::Stale);
                }
                let refreshed = if storage.native_pages() {
                    // Opening a page, paging comments and refreshing are reads.
                    // Advancing another page must not invalidate the owner.
                    matches!(op, "refresh" | "openPage" | "pageComments") && next.is_some()
                        && continued_owner_view(state, result, revision, page)
                        && result["discussion"]["offset"] == start
                } else {
                    op=="refresh" && next.is_some() && result["activeId"]==state["activeId"]
                        && result["snapshot"]["space"]["id"]==state["snapshot"]["space"]["id"]
                        && result["snapshot"]["self"]["id"]==state["snapshot"]["self"]["id"]
                };
                let unchanged = fingerprint == database && result["snapshot"] == state["snapshot"]
                    && next.is_some() && (!storage.native_pages() || op == "list");
                if refreshed || unchanged {
                    *self = SpacesLibrary::Snapshot {
                        digest: digest.clone(),
                        database: fingerprint.clone(),
                        state: result.clone(),
                    };
                    return Ok(Some(result.clone()));
                }
            }
            // An unfamiliar note uses the existing reader only after verifying
            // that the source state used for the handoff is still authoritative.
            let prior = if next.is_some() && read.is_none() {
                storage
                    .spaces_cold_view(digest, current_page, offset, serial, deadline)
                    .map_err(|_| SpacesRequestError::Rejected)?
            } else {
                read
            };
            if !prior
                .as_ref()
                .is_some_and(|(fingerprint, value)| fingerprint == database && value == state)
            {
                *self = SpacesLibrary::RefreshRequired;
                return Err(SpacesRequestError::Stale);
            }
        }
        if op != "list" && matches!(*self, SpacesLibrary::RefreshRequired) {
            return Err(SpacesRequestError::Stale);
        }
        if Instant::now() >= deadline {
            return Err(SpacesRequestError::Rejected);
        }
        Ok(None)
    }
}

struct Source {
    roots: OrdinarySourceRoots,
    owner: Option<OrdinarySpacesOwner>,
}
impl Source {
    fn check(&self) -> Result<(), ProfileError> {
        if let Some(owner) = &self.owner {
            return owner.revalidate();
        }
        self.roots.revalidate()?;
        let parent = &self.roots.handles.directories[0].file;
        for (name, file) in [(MARKER, true), (DIR, false)] {
            match open_relative(parent, name, false, file) {
                Err(ProfileError::MissingEntry) => (),
                Ok(_) => return Err(ProfileError::IdentityChanged),
                Err(error) => return Err(error),
            }
        }
        self.roots.revalidate()
    }
}
impl SpacesStorage for Source {
    fn native_pages(&self) -> bool { true }
    fn spaces_cold_library(&self) -> Read {
        self.check().map_err(|_| ProcessError::Rejected)?;
        match &self.owner {
            Some(owner) => owner.cold_library().map_err(|_| ProcessError::Rejected),
            None => Ok(library::project(br#"{"version":1,"connections":[]}"#)
                .map(|state| ("missing".into(), state))),
        }
    }
    fn spaces_cold_view(
        &self,
        membership: &str,
        page: Option<&str>,
        offset: usize,
        serial: u64,
        deadline: Instant,
    ) -> Read {
        let owner = self.owner.as_ref().ok_or(ProcessError::Rejected)?;
        owner
            .cold_view(membership, page, offset, serial, deadline)
            .map_err(|_| ProcessError::Rejected)
    }
    fn spaces_edit_cold_note(
        &self,
        membership: &str,
        database: &str,
        state: &Value,
        params: &Value,
        deadline: Instant,
    ) -> Result<(String, Value), SpacesPublicationError> {
        self.owner
            .as_ref()
            .ok_or(SpacesPublicationError::Rejected)?
            .edit_cold_page(membership, database, state, params, deadline, true)
    }
    fn spaces_switch_local(
        &mut self, membership: &str, review: Option<(&str, &Value)>, target: &str,
        serial: u64, deadline: Instant,
    ) -> Result<Option<SwitchedSpace>, SpacesPublicationError> {
        self.owner.as_mut().ok_or(SpacesPublicationError::Rejected)?
            .switch_local(membership, review, target, serial, deadline)
    }
    fn spaces_fence_unknown(&mut self) {
        if let Some(owner) = &mut self.owner {
            owner.fence_unknown()
        }
    }
}
fn local_recovery_identity(prior: &Value, current: &Value, membership: &str, serial: u64) -> bool {
    let local = |value: &Value| value["activeId"] == membership && value["serial"] == serial
        && value["snapshot"]["self"]["role"] == "owner"
        && value["spaces"].as_array().is_some_and(|rows| rows.iter().any(|row|
            row["id"] == membership && row["guest"] != true));
    local(prior) && local(current) && prior["snapshot"]["space"]["id"].as_str().is_some_and(|space|
        fenced_guest_identity_matches(&prior["snapshot"], &current["snapshot"], space))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn fenced_local_recovery_requires_same_local_owner() {
    let state = json!({"activeId":"membership","serial":7,"spaces":[{"id":"membership"}],
        "snapshot":{"space":{"id":"room","createdAt":"created"},"self":{"id":"member","joinedAt":"joined","role":"owner"}}});
    assert!(local_recovery_identity(&state, &state, "membership", 7));
    assert!(!local_recovery_identity(&state, &state, "other", 7));
    assert!(!local_recovery_identity(&state, &state, "membership", 8));
    for (path, value) in [("/spaces/0/guest", json!(true)), ("/snapshot/self/role", json!("viewer")),
        ("/snapshot/self/joinedAt", json!("changed")), ("/snapshot/space/createdAt", json!("changed"))] {
        let mut changed = state.clone();
        if path == "/spaces/0/guest" { changed["spaces"][0]["guest"] = value; }
        else { *changed.pointer_mut(path).unwrap() = value; }
        assert!(!local_recovery_identity(&state, &changed, "membership", 7));
    }
}

pub struct OrdinaryLocalSpaces {
    // Stop the loopback endpoint before releasing its source directory owner.
    hub: Option<listener::LocalHub>,
    reviewed_people: Option<Value>,
    work_transfer:SpaceWorkTransfer,
    pending_join: Option<Value>,
    recovery_review: Option<join_recovery::JoinRecoveryReview>,
    #[cfg(test)]
    interrupt_join: u8,
    guest_join_review: Option<super::guest_join::JoinReview>,
    guest_reconnect: Option<GuestReconnect>,
    guest_session: Option<GuestSession>,
    // Read-only recovery proof after an indeterminate guest mutation.
    fenced_guest: Option<GuestSession>,
    fenced_local: Option<(String, Value)>,
    #[cfg(test)]
    leave_create_pending: bool,
    source: Source,
    library: SpacesLibrary,
    fenced: bool,
}
impl OrdinaryLocalSpaces {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let mut owner = match OrdinarySpacesOwner::open_scoped(roots.clone(), false) {
            Ok(mut owner) => {
                owner.recover_creation(Instant::now()+std::time::Duration::from_secs(10))?;
                Some(owner)
            }
            Err(ProfileError::MissingEntry) => None,
            Err(error) => return Err(error),
        };
        let pending_join = match &mut owner {
            Some(owner) => owner.pending_join(Instant::now()+std::time::Duration::from_secs(10))?,
            None => None,
        };
        let source = Source { roots, owner };
        source.check()?;
        Ok(Self {
            hub: None,
            reviewed_people: None,
            work_transfer:SpaceWorkTransfer::default(),
            pending_join,
            recovery_review: None,
            #[cfg(test)]
            interrupt_join: 0,
            guest_join_review: None,
            guest_reconnect: None,
            guest_session: None,
            fenced_guest: None,
            fenced_local: None,
            #[cfg(test)]
            leave_create_pending: false,
            source,
            library: SpacesLibrary::Cold,
            fenced: false,
        })
    }
    fn local_recovery_grant(&self) -> Option<(String, Value)> {
        if self.guest_session.is_some() { return None; }
        match &self.library {
            SpacesLibrary::Snapshot { digest, state, .. } => Some((digest.clone(), state.clone())),
            _ => None,
        }
    }

    /// Fresh read-only validation of the original local owner while fenced.
    /// The newly opened owner is scoped to this method and cannot publish.
    pub fn check_fenced_local_access(
        &mut self, membership: &str, serial: u64, deadline: Instant,
    ) -> Result<bool, SpacesRequestError> {
        use SpacesRequestError::Stale;
        if !self.fenced || Instant::now() >= deadline { return Err(Stale); }
        let (digest, prior) = self.fenced_local.as_ref().ok_or(Stale)?;
        if !local_recovery_identity(prior, prior, membership, serial) { return Err(Stale); }
        self.source.check().map_err(|_| Stale)?;
        let fresh = OrdinarySpacesOwner::open_scoped(self.source.roots.clone(), false).map_err(|_| Stale)?;
        let (_, current) = fresh.cold_view(digest, None, 0, serial, deadline)
            .map_err(|_| Stale)?.ok_or(Stale)?;
        if !local_recovery_identity(prior, &current, membership, serial) { return Err(Stale); }
        self.source.check().map_err(|_| Stale)?;
        let (after, library) = fresh.cold_library().map_err(|_| Stale)?.ok_or(Stale)?;
        if &after != digest || library["activeId"] != membership { return Err(Stale); }
        if Instant::now() >= deadline { return Err(Stale); }
        Ok(true)
    }

    pub fn request(
        &mut self,
        params: &Value,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        if self.fenced{return Err(SpacesRequestError::UnknownOutcome);}
        // A reviewed grant can only be used by the next matching confirmation.
        // Drop the retained secret and peer handle when the user moves on.
        if params["operation"] != "join" { self.guest_join_review = None; }
        if params["operation"] != "openGuest" { self.guest_reconnect = None; }
        if params["operation"] != "resolveJoinRecovery" { self.recovery_review = None; }
        if self.pending_join.is_some() {
            match params["operation"].as_str() {
                Some("list" | "reviewJoinRecovery" | "resolveJoinRecovery" | "forgetJoinRecovery") => return self.request_join_recovery(params, deadline),
                Some("join" | "reviewJoin") => return Err(SpacesRequestError::Rejected),
                _ => (),
            }
        }
        if matches!(params["operation"].as_str(),Some("listWork"|"reviewWork"|"publishWork"|"copyToWork")){
            let original_guest = self.guest_session.clone();
            let original_local = self.local_recovery_grant();
            let result=self.transfer_work(params,deadline);
            if matches!(result,Err(SpacesRequestError::UnknownOutcome)){self.fenced=true;self.hub.take();self.fenced_guest=original_guest;self.fenced_local=original_local;self.guest_session=None;}
            if matches!(result,Err(SpacesRequestError::Stale)){self.library=SpacesLibrary::RefreshRequired;self.guest_session=None;self.work_transfer=Default::default();}
            if matches!(result,Err(SpacesRequestError::GuestConnectivity(_))) {
                // Match the normal guest request path. Neither a reviewed Work
                // transfer nor the guest view can survive an unverified peer.
                self.library = SpacesLibrary::Cold;
                self.guest_session = None;
                self.work_transfer = Default::default();
            }
            return result;
        }
        self.work_transfer=Default::default();
        let result=self.request_space(params,deadline)?;
        if params["operation"]=="readArtifact"{self.work_transfer.from_space=SharedWorkPage::from_read(&result);}
        Ok(result)
    }
    fn request_space(&mut self,params:&Value,deadline:Instant)->Result<Value,SpacesRequestError>{
        if self.fenced {
            return Err(SpacesRequestError::UnknownOutcome);
        }
        if self.guest_session.is_some() && params == &json!({"operation":"list"}) {
            self.guest_session=None;
            self.library=SpacesLibrary::Cold;
        }
        if matches!(params["operation"].as_str(),Some("reviewJoin"|"join"|"reviewGuest"|"openGuest"))
            || self.guest_session.is_some() && matches!(params["operation"].as_str(),Some("refresh"|"openPage"|"pageComments"|"savePage"|"restorePage"|"readRevision"|"comment"|"resolveComment"|"reviewPeople"|"readArtifact"|"invite"|"revokeInvite"|"removeMember")) {
            let original_guest = self.guest_session.clone();
            let result=self.guest_request(params,deadline);
            if matches!(result,Err(SpacesRequestError::UnknownOutcome)){self.fenced=true;self.hub.take();self.fenced_guest=original_guest;self.guest_session=None;}
            if matches!(result,Err(SpacesRequestError::Stale | SpacesRequestError::GuestConnectivity(_))){self.guest_session=None;self.library=SpacesLibrary::Cold;}
            return result;
        }
        if self.guest_session.is_some() && matches!(params["operation"].as_str(),Some("create"|"select")) {
            self.guest_session=None;
            self.library=SpacesLibrary::Cold;
            return Err(SpacesRequestError::Stale);
        }
        if params["operation"] == "compareRevision" && self.guest_session.is_some() {
            return Err(SpacesRequestError::Rejected);
        }
        if matches!(params["operation"].as_str(),Some("reviewPeople"|"invite"|"revokeInvite"|"removeMember"|"readArtifact"|"compareRevision")){
            let original_local = self.local_recovery_grant();
            let reply=self.share(params,deadline);
            if matches!(reply,Err(SpacesRequestError::UnknownOutcome)){self.fenced=true;self.hub.take();self.fenced_local=original_local;}
            if matches!(reply,Err(SpacesRequestError::Stale)){self.library=SpacesLibrary::RefreshRequired;self.reviewed_people=None;}
            return reply;
        }
        self.reviewed_people=None;
        if params["operation"]=="create" {
            let result=self.create_space(params,deadline);
            if matches!(result,Err(SpacesRequestError::UnknownOutcome)){self.fenced=true;self.hub.take();}
            return result;
        }
        if !matches!(
            params["operation"].as_str(),
            Some(
                "list"
                    | "refresh"
                    | "openPage"
                    | "pageComments"
                    | "select"
                    | "savePage"
                    | "restorePage"
                    | "comment"
                    | "resolveComment"
            )
        ) || !serde_json::to_vec(params).is_ok_and(|b| b.len() <= 800000)
        {
            return Err(SpacesRequestError::Rejected);
        }
        if matches!(self.library, SpacesLibrary::RefreshRequired)
            && params == &json!({"operation":"list"})
        {
            self.library = SpacesLibrary::Cold;
        }
        let original_local = self.local_recovery_grant();
        let result = self.library.try_request(&mut self.source, params, deadline);
        if matches!(result, Err(SpacesRequestError::UnknownOutcome)) {
            self.fenced_local = original_local;
            self.fenced = true;
            self.hub.take();
        }
        result?.ok_or(SpacesRequestError::Rejected)
    }
}


#[cfg(test)]
impl OrdinaryLocalSpaces {
    pub(crate) fn interrupt_join_at(&mut self, phase:u8) { self.interrupt_join=phase; }
    pub(crate) fn interrupt_next_creation_after_commit(&mut self) {self.leave_create_pending=true;}
}
include!("ordinary_spaces_host_resume.rs");
include!("ordinary_spaces_content_archive.rs");
include!("ordinary_spaces_create_session.rs");
include!("ordinary_spaces_import_session.rs");
include!("ordinary_spaces_recover_session.rs");
include!("ordinary_spaces_collaboration.rs");
include!("ordinary_spaces_work.rs");

include!("ordinary_spaces_guest_actor.rs");
