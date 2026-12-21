#[test]
fn claimed_guest_owner_administers_original_hub_and_viewer_is_denied() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesRequestError};
    use serde_json::{json, Value};
    use std::time::{Duration,Instant};
    fn call(s: &mut Spaces, p: Value) -> Result<Value, SpacesRequestError> {
        s.request(&p, Instant::now() + Duration::from_secs(12))
    }
    fn join(s: &mut Spaces, text: &Value, name: &str) -> Value {
        let state = call(s, json!({"operation":"list"})).unwrap();
        let review = call(
            s,
            json!({"operation":"reviewJoin","serial":state["serial"],"invitation":text}),
        )
        .unwrap();
        call(s,json!({"operation":"join","serial":state["serial"],"reviewId":review["join"]["reviewId"],"displayName":name})).unwrap()
    }
    let fixtures = Fixture::new();
    let mut owner =
        Spaces::open(Arc::new(fixtures.create("original-claimed-owner").unwrap())).unwrap();
    let mut guest = Spaces::open(Arc::new(
        fixtures.create("original-invited-viewer").unwrap(),
    ))
    .unwrap();
    let (hub,setup)=OriginalClaimHub::start(&fixtures.root);
    let connected = join(&mut owner, &setup, "Claimed owner");
    assert_eq!(connected["snapshot"]["self"]["role"], "owner");
    let people = call(
        &mut owner,
        json!({"operation":"reviewPeople","serial":connected["serial"]}),
    )
    .unwrap();
    let first = call(
        &mut owner,
        json!({"operation":"invite","serial":people["view"]["serial"],"role":"viewer"}),
    )
    .unwrap();
    let guest_view = join(&mut guest, &first["invitation"], "Guest viewer");
    let guest_people = call(
        &mut guest,
        json!({"operation":"reviewPeople","serial":guest_view["serial"]}),
    )
    .unwrap();
    assert_eq!(guest_people["people"]["invites"], json!([]));
    assert!(matches!(
        call(
            &mut guest,
            json!({"operation":"invite","serial":guest_view["serial"],"role":"editor"})
        ),
        Err(SpacesRequestError::Rejected)
    ));
    // An independent member joined after the owner reviewed the list.
    assert!(matches!(
        call(
            &mut owner,
            json!({"operation":"invite","serial":first["view"]["serial"],"role":"editor"})
        ),
        Err(SpacesRequestError::Stale)
    ));
    let library = call(&mut owner, json!({"operation":"list"})).unwrap();
    let membership = connected["activeId"].clone();
    let review = call(
        &mut owner,
        json!({"operation":"reviewGuest","serial":library["serial"],"id":membership}),
    )
    .unwrap();
    let connected=call(&mut owner,json!({"operation":"openGuest","serial":library["serial"],"reviewId":review["guest"]["reviewId"]})).unwrap();
    let people = call(
        &mut owner,
        json!({"operation":"reviewPeople","serial":connected["serial"]}),
    )
    .unwrap();
    let second = call(
        &mut owner,
        json!({"operation":"invite","serial":people["view"]["serial"],"role":"commenter"}),
    )
    .unwrap();
    let pending = &second["people"]["invites"][0];
    let revoked=call(&mut owner,json!({"operation":"revokeInvite","serial":second["view"]["serial"],"inviteId":pending["id"]})).unwrap();
    assert_eq!(revoked["people"]["invites"][0]["revoked"], true);
    let removed=call(&mut owner,json!({"operation":"removeMember","serial":revoked["view"]["serial"],"memberId":guest_view["snapshot"]["self"]["id"]})).unwrap();
    assert_eq!(removed["people"]["members"].as_array().unwrap().len(), 1);
    assert!(call(
        &mut guest,
        json!({"operation":"refresh","serial":guest_view["serial"]})
    )
    .is_err());
    drop(guest);
    drop(owner);
    hub.close();
}
