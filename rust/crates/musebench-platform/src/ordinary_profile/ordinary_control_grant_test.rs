    include!("ordinary_control_status_test.rs");

    #[test]
    fn disposable_session_is_private_exclusive_and_revoked() {
        use super::super::ordinary_control_grant::OrdinaryControlGrant;
        use serde_json::Value;
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("control-grant").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let path = roots.data_dir().join("native-control");
        let token = "ab".repeat(32);
        let grant = OrdinaryControlGrant::publish(profile.clone(), 12345, &token).unwrap();
        grant.revalidate().unwrap();
        assert!(!format!("{grant:?}").contains(&token));
        let descriptor: Value =
            serde_json::from_slice(&fs::read(path.join("connection.json")).unwrap()).unwrap();
        assert_eq!(descriptor["version"], 1);
        assert_eq!(descriptor["port"], 12345);
        assert_eq!(descriptor["token"], token);
        assert_eq!(descriptor["pid"], std::process::id());
        assert!(OrdinaryControlGrant::publish(profile.clone(), 12345, &token).is_err());
        assert!(fs::rename(path.join("connection.json"), path.join("moved.json")).is_err());
        drop(grant);
        assert!(!path.join("connection.json").exists());
        fs::write(path.join("settings.json"), b"settings-owned-by-electron").unwrap();
        fs::write(path.join("http-grant.json"), b"grant-owned-by-electron").unwrap();
        let profile_for_relay = profile.clone();
        let grant = OrdinaryControlGrant::publish(profile, 12345, &token).unwrap();
        grant.revoke().unwrap();
        assert_eq!(
            fs::read(path.join("settings.json")).unwrap(),
            b"settings-owned-by-electron"
        );
        assert_eq!(
            fs::read(path.join("http-grant.json")).unwrap(),
            b"grant-owned-by-electron"
        );
        assert!(!path.join("connection.json").exists());

        let relay = super::super::ordinary_control_relay::OrdinaryControlRelay::enable(
            profile_for_relay,
            Arc::new(|_| Some(serde_json::json!({"fixture":"read-only"}))),
        )
        .unwrap();
        let script = r#"import {callNativeApp} from './electron/native-mcp-server.mjs';const r=await callNativeApp(process.argv[1],'app_status',{});const value=JSON.parse(r.content[0].text);if(value.fixture!=='read-only')process.exit(1);"#;
        let output = std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["--input-type=module", "-e", script])
            .arg(roots.data_dir())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "original client did not complete the fixture read"
        );
        drop(relay);
        assert!(!path.join("connection.json").exists());
    }
