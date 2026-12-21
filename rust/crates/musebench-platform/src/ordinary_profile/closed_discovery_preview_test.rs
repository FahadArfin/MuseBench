#[cfg(feature = "standalone-image")]
#[test]
fn discovery_catalog_preview_uses_reviewed_job_only() {
    use crate::ordinary_profile::SavedCustomize;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let mut fixture = Fixture::new();
    // Long opaque path components are intentionally withheld by the settings
    // editor. Use a separate fresh sibling with two short entropy fields.
    let mut name = fixture
        .root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    name.insert(19, '-');
    fixture.root.set_file_name(name);
    std::fs::create_dir(&fixture.root).unwrap();
    let exe = fixture.root.join("sample.exe");
    let source = fixture.root.join("sample.rs");
    std::fs::write(&source,r###"
fn main(){
 use std::io::BufRead;
 assert_eq!(std::env::args().skip(1).collect::<Vec<_>>(),["--stdio", "two words", "review café", "", "trailing\\", "say \"hi\""]);
 assert!(std::env::var_os("META_API_KEY").is_none());
 assert_eq!(std::env::var("LANG").unwrap(), "en_US.UTF-8");
 assert_eq!(std::env::var("NO_COLOR").unwrap(), "1");
 assert_eq!(std::env::var("TERM").unwrap(), "dumb");
 assert!(std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).file_name().unwrap().to_str().unwrap().starts_with("catalog-"));
 let mut lines=std::io::stdin().lock().lines();
 assert!(lines.next().unwrap().unwrap().contains("\"initialize\""));
 println!("{}",r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}}"#);
 assert!(lines.next().unwrap().unwrap().contains("notifications/initialized"));
 assert!(lines.next().unwrap().unwrap().contains("tools/list"));
 println!("{}",r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"sample.info","inputSchema":{"type":"object"}},{"name":"filtered","inputSchema":{"type":"object"}}]}}"#);
 if let Some(frame)=lines.next(){
   assert!(frame.unwrap().contains("tools/list"));
   println!("{}",r#"{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"sample.info","inputSchema":{"type":"object"}},{"name":"filtered","inputSchema":{"type":"object"}}]}}"#);
   let call=lines.next().unwrap().unwrap();
   assert!(call.contains("tools/call") && call.contains("sample.info"));
   println!("{}",r#"{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"verified"}]}}"#);
   assert!(lines.next().is_none());
 }
}
"###).unwrap();
    let build = std::process::Command::new("rustc")
        .current_dir(&fixture.root)
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let profile = Arc::new(fixture.create("catalog").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let seed = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-cold-navigation.mjs")
        .args(["seed", &data, &projects])
        .output()
        .unwrap();
    assert!(seed.status.success());
    let ids: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let settings = Path::new(&data)
        .parent()
        .unwrap()
        .join("cli-profile/.config/muse");
    std::fs::create_dir_all(&settings).unwrap();
    let expected = ["--stdio", "two words", "review café", "", "trailing\\", "say \"hi\""];
    let row = json!({"args":expected,"env":{"LANG":"en_US.UTF-8","NO_COLOR":"1","TERM":"dumb"},"command":exe,"disabled_tools":["filtered"],"enabled":false});
    let address = "https://catalog.example.invalid/mcp";
    let remote = json!({"enabled":false,"url":address});
    let header = json!({"enabled":false,"headers":{"Accept-Language":"en"},"url":address});
    let fingerprint = |v: &serde_json::Value| {
        let mut canonical = v.clone();
        canonical.sort_all_objects();
        format!("{:x}", Sha256::digest(canonical.to_string()))
    };
    let grants = json!({"remote":fingerprint(&remote),"header":fingerprint(&header),"sample":fingerprint(&row)});
    std::fs::write(
        settings.join("settings.json"),
        json!({"schema_version":1,"mcp_servers":{"sample":row,"remote":remote,"header":header}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        Path::new(&data).join("extension-reviews.json"),
        json!({"version":1,"mcp":grants,"plugins":null}).to_string(),
    )
    .unwrap();
    let until = || Instant::now() + Duration::from_secs(15);
    let owner = SavedCustomize::open(
        profile,
        ids["projects"][1].as_str().unwrap(),
        ids["chats"][3].as_str(),
        until(),
    )
    .unwrap();
    let report = owner.review_discovery(until()).unwrap();
    let selected = report.rows.iter().find(|r| r.name == "remote").unwrap();
    assert_eq!(
        owner.verify_discovery_endpoint(selected, until()).unwrap(),
        address
    );
    assert!(!format!("{selected:?}").contains(address));
    assert!(!selected.on_demand.as_ref().unwrap().can_verify_executable());
    let localized = report.rows.iter().find(|r| r.name == "header").unwrap();
    assert_eq!(owner.review_discovery_destination(localized, until()).unwrap(),
        (address.to_owned(), json!({"Accept-Language":"en"})));
    assert!(owner.run_remote_discovery(localized, address, &json!({}), until(),
        &json!({"query":""}), None, || true, || panic!("unreviewed headers"), None).is_err());
    for name in ["sample"] {
        let other = report.rows.iter().find(|r| r.name == name).unwrap();
        assert!(owner.verify_discovery_endpoint(other, until()).is_err());
    }
    let grant = owner.synthetic_session_for_vault_test(selected,until()).unwrap();
    let slot = Path::new(&data).join("discovery-native-v1.bin");
    assert!(owner.save_discovery_login(selected,&grant,until(),&||false).is_err());
    assert!(grant.active() && !slot.exists());
    owner.save_discovery_login(selected,&grant,until(),&||true).unwrap();
    assert!(!grant.active());
    let cipher=std::fs::read(&slot).unwrap();
    assert!(!String::from_utf8_lossy(&cipher).contains("fixture-synthetic-access-token"));
    let second = owner.synthetic_session_for_vault_test(selected,until()).unwrap();
    assert!(owner.save_discovery_login(selected,&second,until(),&||true).is_err());
    assert!(second.active());
    second.revoke();
    assert!(std::fs::read(&slot).unwrap()==cipher);
    assert!(owner.restore_discovery_login(selected,until(),&||false).is_err());
    let restored=owner.restore_discovery_login(selected,until(),&||true).unwrap();
    assert!(restored.active() && !slot.exists());
    assert!(owner.restore_discovery_login(selected,until(),&||true).is_err());
    owner.save_discovery_login(selected,&restored,until(),&||true).unwrap();
    owner.erase_discovery_login(until(),&||true).unwrap();
    assert!(!slot.exists());
    let rejected = owner.run_remote_discovery(
        selected,
        "https://changed.invalid/",
        &json!({}),
        until(),
        &json!({"query":""}),
        None,
        || true,
        || panic!("unreviewed destination"),
        None,
    );
    assert!(rejected.is_err());
    let shown = report.rows.iter().find(|r| r.name == "sample").unwrap();
    let (hash, paths) = owner.verify_discovery_executable(shown, until()).unwrap();
    let (program, _, args) = paths.unwrap();
    assert_eq!(program, exe.to_str().unwrap());
    assert_eq!(args.arguments(), expected);
    assert_eq!(args.environment()["LANG"], "en_US.UTF-8");
    assert_eq!(
        hash,
        format!("{:x}", Sha256::digest(std::fs::read(&exe).unwrap()))
    );
    let active = AtomicBool::new(false);
    assert!(owner
        .preview_discovery_catalog(shown, &hash, &args, until(), &AtomicBool::new(true))
        .is_err());
    assert!(owner
        .preview_discovery_catalog(shown, &"0".repeat(64), &args, until(), &active)
        .is_err());
    let names = owner
        .preview_discovery_catalog(shown, &hash, &args, until(), &active)
        .unwrap();
    assert_eq!(names, ["sample.info"]);
    let search = json!({"query":"sample"});
    assert!(owner
        .run_discovery_job(shown, &hash, &Default::default(), until(), &search, None, || true,
            || panic!("changed arguments must not launch"))
        .is_err());
    let mut changed = args.clone();
    changed.environment.clear();
    assert!(owner
        .run_discovery_job(shown, &hash, &changed, until(), &search, None, || true,
            || panic!("changed environment must not launch"))
        .is_err());
    let catalog = owner
        .run_discovery_job(shown, &hash, &args, until(), &search, None, || true, || true)
        .unwrap();
    let row = &catalog["sources"][0];
    let call = musebench_core::discovery_server::Job {
        token: 2,
        search: false,
        args: json!({"sourceId":row["sourceId"],"catalogRevision":row["catalogRevision"],"tool":"sample.info","arguments":{}}),
    };
    assert!(owner
        .run_discovery_job(
            shown,
            &hash,
            &args,
            until(),
            &search,
            Some(&call),
            || true,
            || false
        )
        .is_err());
    let receipt = owner
        .run_discovery_job(
            shown,
            &hash,
            &args,
            until(),
            &search,
            Some(&call),
            || true,
            || true,
        )
        .unwrap();
    assert_eq!(receipt["outcome"], "completed");
    assert_eq!(receipt["result"]["content"][0]["text"], "verified");
    // A newly present protected store must stop anonymous use. Its contents
    // are neither decoded nor passed to the remote adapter.
    std::fs::write(Path::new(&data).join("discovery-oauth.bin"), b"fixture").unwrap();
    assert!(owner.verify_discovery_endpoint(selected, until()).is_err());
    std::fs::write(settings.join("settings.json"), "{}").unwrap();
    assert!(owner
        .preview_discovery_catalog(shown, &hash, &args, until(), &active)
        .is_err());
}
