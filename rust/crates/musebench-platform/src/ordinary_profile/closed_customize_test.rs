#[test]
fn standalone_customize_projects_original_declarations_and_revokes_only_reviewed_selection() {
    use super::super::closed_code_composer::{ColdComposerError, SavedCustomize};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    // The original plain-review writer rejects ancestor AGENTS.md. Use the
    // caller's disposable build directory when available.
    let fixture = Fixture::new();
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| fixture.root.clone())
        .canonicalize()
        .unwrap();
    let path = base.to_str().unwrap();
    let path = Path::new(path.strip_prefix(r"\\?\").unwrap_or(path))
        .join(format!("customize-{:032x}", u128::from_be_bytes(nonce)));
    fs::create_dir(&path).unwrap();
    let profile = Arc::new(
        create_for_test(
            &path.join("cold-customize"),
            &fixture.local,
            &fixture.roaming,
            TestControl::default(),
        )
        .unwrap(),
    );
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let cli_path = normalized_path(&roots.handles.directories[3].file, 0).unwrap();
    let cli = cli_path.strip_prefix(r"\\?\").unwrap().to_owned();
    drop(roots);
    drop(profile);
    let until = || Instant::now() + Duration::from_secs(15);
    let node = |script: &str, mode: &str| {
        let output = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{script}.mjs"))
            .args([mode, &data, &projects])
            .arg(&cli)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let ids: serde_json::Value =
        serde_json::from_slice(&node("native-cold-guidance", "seed")).unwrap();
    let original: serde_json::Value =
        serde_json::from_slice(&node("native-customize-project", "seed")).unwrap();
    let profile = Arc::new(
        reopen_inner(
            &path.join("cold-customize"),
            PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
        )
        .unwrap(),
    );
    let open = || {
        SavedCustomize::open(
            profile.clone(),
            ids["project"].as_str().unwrap(),
            ids["task"].as_str(),
            until(),
        )
        .unwrap()
    };
    let mut personal=SavedCustomize::profile_only(profile.clone(),until()).unwrap();
    assert!(personal.declarations.is_empty() && personal.revoke(until()).is_err());
    assert_eq!(personal.configured_servers.as_ref().unwrap().len(),1);
    let mut before = open();
    assert_eq!(
        serde_json::to_value(&before.declarations).unwrap(),
        original["rows"]
    );
    assert_eq!(
        before.withheld,
        original["withheld"].as_u64().unwrap() as usize
    );
    assert_eq!(before.withheld, 1);
    let servers=before.configured_servers.as_ref().unwrap();assert_eq!(servers.len(),1);
    assert_eq!(servers[0].name,"docs-service");assert!(!servers[0].enabled);assert_eq!(servers[0].transport,original["transport"]);assert_eq!(servers[0].origin.as_deref(),original["origin"].as_str());
    let plugins = before.plugins.as_ref().unwrap();
    assert_eq!(plugins.len(), 1);
    assert!(plugins[0].manifest && plugins[0].enabled);
    assert_eq!(plugins[0].id, "docs-local");
    assert_eq!(plugins[0].capabilities, vec![("skills".into(), 2)]);
    assert!(before.mcp_record);
    assert_eq!(before.project_record, original["plain"].as_bool().unwrap());
    crate::windows_services::VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let skills = before
            .skills(&image, selection, Instant::now() + Duration::from_secs(20))
            .unwrap();
        assert_eq!(skills.omitted, 2);
        assert_eq!(skills.rows.len(), 1);
        let skill = &skills.rows[0];
        assert_eq!(skill.id, "native-notes");
        assert_eq!(skill.scope, "built-in");
        assert_eq!(skill.activation, "user-only");
        assert_eq!(skill.invocation_tokens, Some(8));
        let scoped=personal.skills(&image,selection,Instant::now()+Duration::from_secs(20)).unwrap();
        assert_eq!(scoped.rows.len(),1);assert_eq!(scoped.rows[0].id,"profile-only");
        // Invalidate only the native owner epoch, leaving the database rows intact.
        // A matching stale basis must not authorize a new catalog read.
        let epoch_roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        epoch_roots.handles.code_write_epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        assert!(matches!(before.skills(&image, selection, Instant::now()+Duration::from_secs(20)),
            Err(ColdComposerError::Stale)));
    });
    node("native-customize-project", "independent");
    assert!(matches!(
        before.revoke(until()),
        Err(ColdComposerError::Stale)
    ));
    node("native-customize-project", "retained");
    let mut fresh = open();
    fresh.revoke(until()).unwrap();
    node("native-customize-project", "verify");
}
