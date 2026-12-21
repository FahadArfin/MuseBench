use super::*;
use super::guest_transport::{canonical_origin, GuestError, ReviewedInvitation};
use serde_json::{json, value::RawValue, Value};
use std::time::Instant;
type Members<'a> = std::collections::BTreeMap<serde_bytes::ByteBuf, &'a RawValue>;
fn field<'a>(row:&Members<'a>, key:&str)->Option<&'a RawValue> { row.get(serde_bytes::Bytes::new(key.as_bytes())).copied() }
fn guest_uuid()->Result<String,()> {
    let mut b=[0u8;16];getrandom::fill(&mut b).map_err(|_|())?;b[6]=(b[6]&15)|64;b[8]=(b[8]&63)|128;
    let h=format!("{:032x}",u128::from_be_bytes(b)); Ok(format!("{}-{}-{}-{}-{}",&h[..8],&h[8..12],&h[12..16],&h[16..20],&h[20..]))
}


// Bound to the exact encrypted membership preimage and the caller's UI serial.
// The invitation secret is never present in the public review.
pub(super) struct JoinReview {
    invitation: ReviewedInvitation,
    membership: String,
    serial: u64,
    id: String,
    peer: std::sync::Arc<super::peer::Peer>,
}
impl JoinReview {
    pub(super) fn missing(value:&str, serial:u64)->Result<Self,SpacesPublicationError> {
        if serial>9_007_199_254_740_991 {return Err(SpacesPublicationError::Rejected)}
        let invitation=ReviewedInvitation::parse(value).map_err(|_|SpacesPublicationError::Rejected)?;
        let peer=std::sync::Arc::new(super::peer::Peer::review_origin(&invitation.origin).map_err(|_|SpacesPublicationError::Rejected)?);
        Ok(Self {invitation,membership:"missing".into(),serial,id:guest_uuid().map_err(|_|SpacesPublicationError::Rejected)?,peer})
    }
    pub(super) fn peer(&self) -> std::sync::Arc<super::peer::Peer> { self.peer.clone() }
    pub(super) fn public(&self) -> Value {
        json!({"origin":self.invitation.origin,"spaceId":self.invitation.space_id,"owner":self.invitation.owner,"peer":self.peer.label(),"reviewId":self.id})
    }
}
pub(super) fn same_connection(plain: &[u8], origin:&str, space:&str) -> Option<bool> {
    let top: Members=serde_json::from_slice(plain).ok()?;
    let raw=field(&top,"connections")?;
    let rows:Vec<&RawValue>=serde_json::from_str(raw.get()).ok()?;
    for raw in rows {
        let row: Members=serde_json::from_str(raw.get()).ok()?;
        let url: String=serde_json::from_str(field(&row,"url")?.get()).ok()?;
        let id: String=serde_json::from_str(field(&row,"spaceId")?.get()).ok()?;
        if id==space && canonical_origin(&url).as_deref()==Some(origin) {return Some(true)}
    }
    Some(false)
}
impl OrdinarySpacesOwner {
    pub(super) fn review_guest_join(&self, value:&str, serial:u64) -> Result<JoinReview,SpacesPublicationError> {
        if self.unknown || serial>9_007_199_254_740_991 {return Err(SpacesPublicationError::Rejected)}
        let invitation=ReviewedInvitation::parse(value).map_err(|_|SpacesPublicationError::Rejected)?;
        let membership=self.with_connections(|digest,plain|{
            if library::project(plain).is_none() || same_connection(plain,&invitation.origin,&invitation.space_id)!=Some(false) {return Err(ProfileError::IdentityChanged)}
            Ok(Some(digest.to_owned()))
        }).map_err(|_|SpacesPublicationError::Rejected)?.ok_or(SpacesPublicationError::Rejected)?;
        let id=guest_uuid().map_err(|_|SpacesPublicationError::Rejected)?;
        let peer=std::sync::Arc::new(super::peer::Peer::review_origin(&invitation.origin).map_err(|_|SpacesPublicationError::Rejected)?);
        Ok(JoinReview {invitation,membership,serial,id,peer})
    }
    // One invocation consumes the review. A post-dispatch failure fences further
    // work: the invitation might already have been redeemed by the server.
    pub(super) fn join_guest(&mut self, review:JoinReview, review_id:&str, serial:u64, display:&str, deadline:Instant, #[cfg(test)] interruption:u8) -> Result<(String,String),SpacesRequestError> {
        use SpacesRequestError::{Rejected, UnknownOutcome as Unknown};
        let publication = |e| match e {
            SpacesPublicationError::Rejected => Rejected,
            SpacesPublicationError::Unknown => Unknown,
        };
        if self.unknown || review.id!=review_id || review.serial!=serial || Instant::now()>=deadline {return Err(Rejected)}
        self.with_connections(|digest,plain|{
            if digest!=review.membership || library::project(plain).is_none() || same_connection(plain,&review.invitation.origin,&review.invitation.space_id)!=Some(false) {return Err(ProfileError::IdentityChanged)}
            Ok(Some(()))
        }).map_err(|_|Rejected)?.ok_or(Rejected)?;
        let (nonce, candidate) = review.invitation.recovery_grant().map_err(|_| Rejected)?;
        let intent = self.prepare_join_checkpoint(&review.membership, &review.invitation.origin,
            &review.invitation.space_id, display, review.invitation.owner, &candidate, deadline).map_err(publication)?;
        let token = match review.invitation.join_with_nonce(&review.peer, display, Some(&nonce), deadline) {
            Ok(token) => token,
            Err(GuestError::UnknownOutcome) => return Err(Unknown),
            Err(error) => {
                self.finish_join_checkpoint(&intent).map_err(|_| Unknown)?;
                return Err(match error {
                    GuestError::Connectivity(message) => SpacesRequestError::GuestConnectivity(message),
                    _ => Rejected,
                });
            }
        };
        #[cfg(test)]
        if interruption == 1 { return Err(Unknown); }
        let receipt = self.received_join(intent, &token, deadline).map_err(publication)?;
        #[cfg(test)]
        if interruption == 2 { return Err(Unknown); }
        self.install_join(&receipt, deadline).map_err(|_| Unknown)?.ok_or(Unknown)
    }
}
