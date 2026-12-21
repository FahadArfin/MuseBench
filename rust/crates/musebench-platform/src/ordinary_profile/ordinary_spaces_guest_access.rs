use super::*;
use super::guest_transport::{canonical_origin, GuestToken};

use serde_json::{json,value::RawValue,Value};
type Members<'a> = std::collections::BTreeMap<serde_bytes::ByteBuf, &'a RawValue>;
fn field<'a>(row:&Members<'a>, key:&str)->Option<&'a RawValue> { row.get(serde_bytes::Bytes::new(key.as_bytes())).copied() }


pub(super) struct SavedGuest {
    pub(super) membership: String,
    pub(super) space: String,
    name: String,
    pub(super) origin: String,
    pub(super) token: GuestToken,
}
fn parse_guest(plain:&[u8], id:&str, reviewed_origin:&str) -> Option<SavedGuest> {
    library::project(plain)?;
    let top:Members=serde_json::from_slice(plain).ok()?;
    let rows:Vec<&RawValue>=serde_json::from_str(field(&top,"connections")?.get()).ok()?;
    for row in rows {
        let row:Members=serde_json::from_str(row.get()).ok()?;
        let value=|key| field(&row,key).and_then(|v|serde_json::from_str::<String>(v.get()).ok());
        if value("id")?.as_str()!=id {continue}
        if field(&row,"local")?.get()!="false" {return None}
        let origin=value("url")?;
        if origin!=reviewed_origin {return None}
        if canonical_origin(&origin).as_deref()!=Some(origin.as_str()) {return None}
        let space=value("spaceId")?;
        if !library::uuid(&space) {return None}
        let token=zeroize::Zeroizing::new(value("token")?);
        let token=GuestToken::from_saved(&token)?;
        // The source String remains zeroizing; the guest token has its own
        // zeroizing copy for the duration of this explicitly reviewed session.
        return Some(SavedGuest {membership:id.to_owned(),name:value("name")?,space,origin,token});
    }
    None
}
impl OrdinarySpacesOwner {
    pub(super) fn saved_guest_review(&self, membership:&str) -> Result<Option<Value>,ProfileError> {
        self.with_connections(|digest,plain|{
            if library::project(plain).is_none() {return Ok(None)}
            let top:Members=serde_json::from_slice(plain).map_err(|_|ProfileError::IdentityChanged)?;
            let rows:Vec<&RawValue>=serde_json::from_str(field(&top,"connections").ok_or(ProfileError::IdentityChanged)?.get()).map_err(|_|ProfileError::IdentityChanged)?;
            for raw in rows {
                let row:Members=serde_json::from_str(raw.get()).map_err(|_|ProfileError::IdentityChanged)?;
                let value=|key|field(&row,key).and_then(|v|serde_json::from_str::<String>(v.get()).ok());
                if value("id").as_deref()!=Some(membership) {continue}
                let origin=value("url").ok_or(ProfileError::IdentityChanged)?;
                if let Some(found)=parse_guest(plain,membership,&origin) {
                    return Ok(Some(json!({"id":found.membership,"spaceId":found.space,"origin":found.origin,"digest":digest})));
                }
                return Ok(None)
            }
            Ok(None)
        })
    }
    // Selection is published only after a successful reviewed live read.
    pub(super) fn select_saved_guest(&mut self, digest:&str, membership:&str, origin:&str, view:&Value, deadline:std::time::Instant) -> Result<String,SpacesPublicationError> {
        use crate::protection::{seal_ordinary_record,SecretPurpose};
        use SpacesPublicationError::{Rejected,Unknown};
        if self.unknown || std::time::Instant::now()>=deadline {return Err(Rejected)}
        let prepared=self.with_connections(|actual,plain|{
            let saved=parse_guest(plain,membership,origin).ok_or(ProfileError::IdentityChanged)?;
            if actual!=digest || view["activeId"]!=membership || view["snapshot"]["space"]["id"]!=saved.space {return Err(ProfileError::IdentityChanged)}
            let name=view["snapshot"]["space"]["name"].as_str().ok_or(ProfileError::IdentityChanged)?;
            let top:Members=serde_json::from_slice(plain).map_err(|_|ProfileError::IdentityChanged)?;
            let active:Option<String>=match field(&top,"activeId") {Some(raw)=>serde_json::from_str(raw.get()).map_err(|_|ProfileError::IdentityChanged)?,None=>None};
            if active.as_deref()==Some(membership) && saved.name==name {return Ok(Some(None))}
            let mut next=super::switching::membership_record(plain,membership,Some(view),None).ok_or(ProfileError::IdentityChanged)?;
            let cipher=seal_ordinary_record(&mut next,SecretPurpose::Spaces).map_err(|_|ProfileError::IdentityChanged)?;
            Ok(Some(Some(cipher)))
        }).map_err(|_|Rejected)?.ok_or(Rejected)?;
        let Some(cipher)=prepared else {return Ok(digest.to_owned())};
        if digest.len()!=64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {return Err(Rejected)}
        let mut previous=[0u8;32];
        for (i,b) in previous.iter_mut().enumerate() {*b=u8::from_str_radix(&digest[i*2..i*2+2],16).map_err(|_|Rejected)?;}
        self.publish_bytes("connections","connections.bin",".connections-",Some(previous),&cipher,deadline).map_err(|e|match e {Rejected=>Rejected,Unknown=>Unknown})?;
        Ok(format!("{:x}",Sha256::digest(&cipher)))
    }
    pub(super) fn saved_guest(&self, digest:&str, membership:&str, reviewed_origin:&str) -> Result<Option<SavedGuest>,ProfileError> {
        self.with_connections(|actual,plain|{
            if actual!=digest {return Err(ProfileError::IdentityChanged)}
            Ok(parse_guest(plain,membership,reviewed_origin))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_https_saved_guest_is_scoped_to_exact_origin_and_membership() {
        let id = "10000000-0000-0000-0000-000000000001";
        let space = "10000000-0000-0000-0000-000000000002";
        let origin = "https://spaces.example.com:8443";
        let token = "x".repeat(43);
        let value = json!({"version":1,"activeId":id,"connections":[{
            "id":id,"spaceId":space,"url":origin,"name":"Remote","local":false,"token":token
        }]});
        let plain = serde_json::to_vec(&value).unwrap();
        let view = library::project(&plain).unwrap();
        assert_eq!(view["spaces"], json!([{"id":id,"name":"Remote","guest":true,"origin":origin}]));
        assert!(view["activeId"].is_null());
        assert!(!view.to_string().contains(&token));
        let guest = parse_guest(&plain, id, origin).unwrap();
        assert_eq!(guest.origin, origin);
        assert_eq!(guest.space, space);
        assert!(parse_guest(&plain, id, "https://spaces.example.com").is_none());
        assert!(parse_guest(&plain, space, origin).is_none());
    }
}
