#[test]
fn original_sent_attachments_and_long_history_page_without_controller_or_workspace_reads() {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("rich-history").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let out = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-rich-history.mjs",
            &data,
            &projects,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let t = v["taskId"].as_str().unwrap();
    let m = v["messageId"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);
    let read = |before: Option<&str>, at: bool| {
        roots
            .read_bootstrap_history_page(t, before, at, until())
            .unwrap()
            .unwrap()
    };
    let ids = |p: &serde_json::Value| {
        p["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].clone())
            .collect::<Vec<_>>()
    };
    let latest = read(None, false);
    assert_eq!(ids(&latest), v["latest"].as_array().unwrap().clone());
    assert_eq!(
        latest["messages"].as_array().unwrap().last().unwrap()["unverifiedAttachments"],
        true
    );
    assert_eq!(
        latest["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "original-nul")
            .unwrap()["text"],
        v["originalNul"]
    );
    let long = latest["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "long-text")
        .unwrap();
    assert_eq!(long["textLength"], v["part0"]["size"]);
    assert_eq!(
        *long["textUnits"].as_array().unwrap().last().unwrap(),
        v["part0"]["last"]
    );
    let revision = long["revision"].as_str().unwrap();
    {
        use super::super::ordinary_appearance_store::SavedReplyFeedback;
        use sha2::{Digest,Sha256};
        let p=v["projectId"].as_str().unwrap();
        let user_revision = latest["messages"].as_array().unwrap().last().unwrap()["revision"].as_str().unwrap();
        assert_eq!(roots.read_complete_saved_message(p,t,"bad-attachment",user_revision,"user",until()).unwrap().as_deref(), Some("Readable despite damaged attachment"));
        assert!(roots.read_complete_saved_reply(p,t,"bad-attachment",user_revision,until()).is_err());
        assert!(roots.verify_saved_reply(p,t,"bad-attachment",user_revision,until()).is_err());
        assert!(roots.read_complete_saved_message(p,t,"long-text",revision,"system",until()).is_err());
        let complete=roots.read_complete_saved_reply(p,t,"long-text",revision,until()).unwrap().unwrap();
        assert_eq!(format!("{:x}",Sha256::digest(complete)),v["replySha256"]);
        assert!(roots.read_complete_saved_reply(p,t,"long-text",&"0".repeat(64),until()).is_err());
        assert!(roots.read_complete_saved_reply("other",t,"long-text",revision,until()).is_err());
        let slot=Path::new(&data).join("settings-local-storage.json");
        std::fs::write(&slot,br#"{"unrelated":"original"}"#).unwrap();
        let set=|expected|SavedReplyFeedback::set(profile.clone(),p,t,"long-text",revision,expected,until());
        assert_eq!(set(false).unwrap(),true);
        assert!(set(false).is_err());
        let key=format!("musebench-response-feedback:{t}:long-text");
        let stored:serde_json::Value=serde_json::from_slice(&std::fs::read(&slot).unwrap()).unwrap();
        assert_eq!(stored,serde_json::json!({"unrelated":"original", (key):"helpful"}));
        assert_eq!(SavedReplyFeedback::read(profile.clone(),t,&["long-text".into()]).unwrap()["long-text"],true);
        assert_eq!(set(true).unwrap(),false);
        let clipped=latest["messages"].as_array().unwrap().iter().find(|m|m["id"]=="truncated-reply").unwrap()["revision"].as_str().unwrap();
        assert!(roots.read_complete_saved_reply(p,t,"truncated-reply",clipped,until()).is_err());
        assert!(SavedReplyFeedback::set(profile.clone(),p,t,"truncated-reply",clipped,false,until()).unwrap());
        assert!(!SavedReplyFeedback::set(profile.clone(),p,t,"truncated-reply",clipped,true,until()).unwrap());
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(slot).unwrap()).unwrap(),serde_json::json!({"unrelated":"original"}));
    }
    let part = roots
        .read_bootstrap_history_part(t, "long-text", revision, 12000, until())
        .unwrap()
        .unwrap();
    assert_eq!(part["textUnits"][0], v["part1"]["first"]);
    assert!(part["displayText"]
        .as_str()
        .unwrap()
        .starts_with("🌙after before"));
    assert!(roots
        .read_bootstrap_history_part(t, "long-text", "stale", 12000, until())
        .is_err());
    let mut page = latest;
    let mut all = std::collections::BTreeSet::new();
    let mut empty_end = false;
    for _ in 0..64 {
        for id in ids(&page) {
            assert!(all.insert(id.as_str().unwrap().to_owned()));
        }
        if let Some(before) = page["before"].as_str() {
            page = read(Some(before), false);
        } else {
            empty_end = true;
            break;
        }
    }
    assert!(empty_end && all.len() > 500);
    assert_eq!(all.len() as u64, v["total"].as_u64().unwrap());
    let next = roots
        .read_bootstrap_history_after(t, page["after"].as_str().unwrap(), until())
        .unwrap()
        .unwrap();
    assert!(!next["messages"].as_array().unwrap().is_empty());
    let around = read(Some(m), true);
    let message = around["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(message["id"], m);
    assert_eq!(message["text"], "Look at this source and screen.");
    let a = message["attachments"].as_array().unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(a[0]["name"], "notes.txt");
    assert_eq!(a[0]["hash"], v["hash"]);
    assert_eq!(a[0]["snapshot"], v["source"]);
    assert_eq!(a[1]["kind"], "image");
    assert_eq!(a[1]["hash"], v["image"]["id"]);
    assert_eq!(a[1]["name"], "screen.png");
    assert_eq!(a[2]["name"], "Review target");
    assert_eq!(a[2]["note"], "Make the caption readable");
    assert!(a[2].get("page").is_none());
}
