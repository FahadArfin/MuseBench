#[test]
fn spaces_parked_recovery_scopes_local_owner_page_and_compare_write() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces,SpacesDraftContent,SpacesDraftKey,
        SpacesDraftRecord,SpacesDraftRecovery};
    use serde_json::{json,Value};
    use std::time::{Duration,Instant};

    fn call(owner:&mut OrdinaryLocalSpaces,request:Value)->Value {
        owner.request(&request,Instant::now()+Duration::from_secs(15)).unwrap()
    }
    fn key(view:&Value)->SpacesDraftKey {
        SpacesDraftKey {
            membership:view["activeId"].as_str().unwrap().into(),
            room:view["snapshot"]["space"]["id"].as_str().unwrap().into(),
            member:view["snapshot"]["self"]["id"].as_str().unwrap().into(),
            created_at:view["snapshot"]["space"]["createdAt"].as_str().unwrap().into(),
            joined_at:view["snapshot"]["self"]["joinedAt"].as_str().unwrap().into(),
            role:view["snapshot"]["self"]["role"].as_str().unwrap().into(),
            guest_grant:None,
            page:view["page"]["id"].as_str().map(str::to_owned),
            revision:view["page"]["revision"].as_u64(),
        }
    }
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("spaces-protected-drafts").unwrap());
    let mut owner=OrdinaryLocalSpaces::open(profile.clone()).unwrap();
    let list=call(&mut owner,json!({"operation":"list"}));
    let room=call(&mut owner,json!({"operation":"create","serial":list["serial"],
        "name":"Synthetic recovery room","displayName":"Synthetic owner"}));
    let view=call(&mut owner,json!({"operation":"savePage","serial":room["serial"],
        "pageId":null,"expectedRevision":null,"title":"Saved note","body":"Saved body"}));
    let current=key(&view);
    let mut new_note=current.clone();
    new_note.page=None;
    new_note.revision=None;
    let note=SpacesDraftRecord {key:current.clone(),content:SpacesDraftContent::Note {
        title:"Unsent note".into(),body:"Private draft 🧭".into()},
    };
    let comment=SpacesDraftRecord {key:current.clone(),content:SpacesDraftContent::Comment {
        text:"Unsent comment".into()},
    };
    let blank=SpacesDraftRecord {key:new_note.clone(),content:SpacesDraftContent::Note {
        title:"New local draft".into(),body:"Unsent new note".into()},
    };
    let mut review=SpacesDraftRecovery::review(profile.clone()).unwrap();
    let mut stale=SpacesDraftRecovery::review(profile.clone()).unwrap();
    review.checkpoint(&profile,&[note.clone(),comment.clone(),blank.clone()]).unwrap();
    assert_eq!(review.counts(),(2,1));
    assert!(stale.discard_scope(&profile,&current).is_err());
    let mut conflict=comment.clone();
    conflict.content=SpacesDraftContent::Comment{text:"Competing unsent edit".into()};
    assert!(review.checkpoint(&profile,&[conflict]).is_err());
    let saved=review.restore(&profile,&current).unwrap();
    assert!(saved==vec![note.clone(),comment.clone()]);
    let mut newer=current.clone();
    newer.revision=Some(current.revision.unwrap()+1);
    assert!(review.restore(&profile,&newer).is_err());

    let unchanged=call(&mut owner,json!({"operation":"openPage","serial":view["serial"],"pageId":current.page}));
    assert_eq!(unchanged["page"]["title"],"Saved note");
    assert_eq!(unchanged["page"]["body"],"Saved body");
    drop(owner);
    let mut reopened=SpacesDraftRecovery::review(profile.clone()).unwrap();
    assert!(reopened.discard_scope(&profile,&current).is_err(),"a count-only review must not authorize discard");
    assert!(reopened.restore(&profile,&current).unwrap()==vec![note,comment]);
    assert!(reopened.discard_scope(&profile,&new_note).is_err(),"reviewing a page must not authorize another key");
    reopened.discard_scope(&profile,&current).unwrap();
    assert_eq!(reopened.counts(),(1,0));
    assert!(reopened.restore(&profile,&current).unwrap().is_empty());
    assert!(reopened.restore(&profile,&new_note).unwrap()==vec![blank]);
    reopened.discard_scope(&profile,&new_note).unwrap();
    assert!(!reopened.occupied());

}

#[test]
fn spaces_parked_inventory_cleans_stale_scope_and_copies_only_retained_owner_revision() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces,SpacesDraftContent,SpacesDraftKey,
        SpacesDraftRecord,SpacesDraftRecovery};
    use serde_json::{json,Value};
    use std::time::{Duration,Instant};

    fn call(owner:&mut OrdinaryLocalSpaces,request:Value)->Value {
        owner.request(&request,Instant::now()+Duration::from_secs(15)).unwrap()
    }
    fn key(view:&Value)->SpacesDraftKey {
        SpacesDraftKey {
            membership:view["activeId"].as_str().unwrap().into(),
            room:view["snapshot"]["space"]["id"].as_str().unwrap().into(),
            member:view["snapshot"]["self"]["id"].as_str().unwrap().into(),
            created_at:view["snapshot"]["space"]["createdAt"].as_str().unwrap().into(),
            joined_at:view["snapshot"]["self"]["joinedAt"].as_str().unwrap().into(),
            role:view["snapshot"]["self"]["role"].as_str().unwrap().into(),
            guest_grant:None,
            page:view["page"]["id"].as_str().map(str::to_owned),
            revision:view["page"]["revision"].as_u64(),
        }
    }
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("spaces-stale-draft-inventory").unwrap());
    let mut owner=OrdinaryLocalSpaces::open(profile.clone()).unwrap();
    let list=call(&mut owner,json!({"operation":"list"}));
    let room=call(&mut owner,json!({"operation":"create","serial":list["serial"],
        "name":"Synthetic original room","displayName":"Synthetic owner"}));
    let page=call(&mut owner,json!({"operation":"savePage","serial":room["serial"],
        "pageId":null,"expectedRevision":null,"title":"Saved note","body":"Revision one"}));
    let original=key(&page);
    let draft=SpacesDraftRecord {key:original.clone(),content:SpacesDraftContent::Note {
        title:"Unsent earlier draft".into(),body:"Private earlier draft".into()},
    };
    let comment=SpacesDraftRecord {key:original.clone(),content:SpacesDraftContent::Comment {
        text:"Unsent earlier comment".into()},
    };
    let mut store=SpacesDraftRecovery::review(profile.clone()).unwrap();
    store.checkpoint(&profile,&[draft.clone(),comment.clone()]).unwrap();
    let advanced=call(&mut owner,json!({"operation":"savePage","serial":page["serial"],
        "pageId":original.page,"expectedRevision":original.revision,
        "title":"Saved note changed","body":"Revision two"}));
    let current=key(&advanced);
    assert!(current.revision>original.revision);
    let mut reviewed=SpacesDraftRecovery::review(profile.clone()).unwrap();
    let inventory=reviewed.inventory(&profile).unwrap();
    assert_eq!(inventory.len(),1);
    let selected=inventory[0].clone();
    assert!(selected.key==original);
    assert_eq!((selected.notes,selected.comments),(1,1));
    let mut unreviewed=SpacesDraftRecovery::review(profile.clone()).unwrap();
    assert!(unreviewed.discard_inventory_scope(&profile,&selected).is_err());
    let mut forged=selected.clone();
    forged.notes=2;
    assert!(reviewed.discard_inventory_scope(&profile,&forged).is_err());
    assert!(reviewed.copy_earlier(&profile,&selected,&current).unwrap()==vec![draft,comment]);
    assert!(reviewed.discard_scope(&profile,&original).is_err());
    assert!(reviewed.restore(&profile,&original).is_err());
    let selected=reviewed.inventory(&profile).unwrap().remove(0);

    // A later valid checkpoint changes the shared slot, so the former
    // inventory must not delete even its originally selected scope.
    let other=call(&mut owner,json!({"operation":"create","serial":advanced["serial"],
        "name":"Synthetic other room","displayName":"Other owner"}));
    let other_key=key(&other);
    let unrelated=SpacesDraftRecord {key:other_key.clone(),content:SpacesDraftContent::Note {
        title:"Other parked note".into(),body:"Keep unrelated text".into()},
    };
    let mut checkpoint=SpacesDraftRecovery::review(profile.clone()).unwrap();
    checkpoint.checkpoint(&profile,&[unrelated.clone()]).unwrap();
    assert!(reviewed.discard_inventory_scope(&profile,&selected).is_err());

    let mut cleanup=SpacesDraftRecovery::review(profile.clone()).unwrap();
    let inventory=cleanup.inventory(&profile).unwrap();
    assert_eq!(inventory.len(),2);
    let selected=inventory.iter().find(|row|row.key==original).unwrap().clone();
    assert!(cleanup.copy_earlier(&profile,&selected,&current).is_err(),
        "a different active room cannot read the old protected text");
    cleanup.discard_inventory_scope(&profile,&selected).unwrap();
    let inventory=cleanup.inventory(&profile).unwrap();
    assert_eq!(inventory.len(),1);
    assert!(inventory[0].key==other_key);
    assert!(cleanup.restore(&profile,&other_key).unwrap()==vec![unrelated]);
}
#[test]
fn spaces_parked_recovery_preserves_other_recovery_kinds_and_rejects_stale_slot_cas() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces, SpacesDraftContent, SpacesDraftKey,
        SpacesDraftRecord, SpacesDraftRecovery};
    use super::super::dictation_recovery_store::{DictationRecoveryStore, RecoveryError};
    use serde_json::json;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("spaces-shared-recovery").unwrap());
    let mut owner = OrdinaryLocalSpaces::open(profile.clone()).unwrap();
    let list = owner.request(&json!({"operation":"list"}),
        Instant::now()+Duration::from_secs(15)).unwrap();
    let room = owner.request(&json!({"operation":"create","serial":list["serial"],
        "name":"Synthetic shared recovery room","displayName":"Synthetic owner"}),
        Instant::now()+Duration::from_secs(15)).unwrap();
    let key = SpacesDraftKey {
        membership:room["activeId"].as_str().unwrap().into(),
        room:room["snapshot"]["space"]["id"].as_str().unwrap().into(),
        member:room["snapshot"]["self"]["id"].as_str().unwrap().into(),
        created_at:room["snapshot"]["space"]["createdAt"].as_str().unwrap().into(),
        joined_at:room["snapshot"]["self"]["joinedAt"].as_str().unwrap().into(),
        role:room["snapshot"]["self"]["role"].as_str().unwrap().into(),
        guest_grant:None,
        page:None,
        revision:None,
    };
    let note = SpacesDraftRecord {key:key.clone(),content:SpacesDraftContent::Note {
        title:"Synthetic unsent Spaces title".into(),
        body:"Synthetic private Spaces text".into(),
    }};

    // Only Spaces content is decoded in this fixture; the Work record is an
    // opaque marker for another native owner of the same recovery envelope.
    {
        let mut store = DictationRecoveryStore::open(profile.clone()).unwrap();
        let speech = store.read_target("project",Some("chat")).unwrap();
        store.commit_target(&speech,Some("Synthetic dictation")).unwrap();
        let work = store.read_work_plain().unwrap();
        store.commit_target(&work,Some("Opaque Work record")).unwrap();
    }

    let mut parked = SpacesDraftRecovery::review(profile.clone()).unwrap();
    assert!(!parked.occupied());
    {
        let mut store = DictationRecoveryStore::open(profile.clone()).unwrap();
        let speech = store.read_target("project",Some("chat")).unwrap();
        store.commit_target(&speech,Some("Updated dictation")).unwrap();
    }
    parked.checkpoint(&profile,&[note.clone()]).unwrap();

    {
        let mut store = DictationRecoveryStore::open(profile.clone()).unwrap();
        let speech = store.read_target("project",Some("chat")).unwrap();
        let work = store.read_work_plain().unwrap();
        let spaces = store.read_spaces_parked().unwrap();
        let sealed = spaces.text().unwrap();
        assert_eq!(speech.text(),Some("Updated dictation"));
        assert_eq!(work.text(),Some("Opaque Work record"));
        assert!(!sealed.contains("Synthetic private Spaces text"));
        let raw = store.load().unwrap().unwrap();
        assert!(!std::str::from_utf8(&raw).unwrap().contains("Synthetic unsent Spaces title"));

        store.commit_target(&speech,Some("Latest dictation")).unwrap();
        assert!(matches!(store.commit_target(&work,Some("Stale Work update")),Err(RecoveryError::Conflict)));
        assert!(matches!(store.commit_target(&spaces,None),Err(RecoveryError::Conflict)));
        let work = store.read_work_plain().unwrap();
        store.commit_target(&work,Some("Updated opaque Work record")).unwrap();
        assert_eq!(store.read_spaces_parked().unwrap().text(),Some(sealed));
    }

    // An unrelated row update does not invalidate the Spaces-specific review.
    assert!(parked.restore(&profile,&key).unwrap()==vec![note]);
    parked.discard_scope(&profile,&key).unwrap();
    assert!(!parked.occupied());
    let store = DictationRecoveryStore::open(profile.clone()).unwrap();
    assert_eq!(store.read_target("project",Some("chat")).unwrap().text(),Some("Latest dictation"));
    assert_eq!(store.read_work_plain().unwrap().text(),Some("Updated opaque Work record"));
    assert_eq!(store.read_spaces_parked().unwrap().text(),None);
}
