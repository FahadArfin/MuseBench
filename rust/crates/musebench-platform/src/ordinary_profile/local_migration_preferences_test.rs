#[test]
fn original_preferences_export_reopens_and_preserves_edits_on_rollback() {
    use crate::ordinary_profile::{open_existing_migration_profile, SavedAppearance};
    use crate::storage::{prepare_local_migration_from_review, prepare_local_rollback, review_local_migration_source};
    let fixture = Fixture::new();
    let original = |action: &str, dir: &Path| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg("test/fixtures/native-portable-preferences.mjs").arg(action).arg(dir).output().unwrap();
        assert!(out.status.success(), "{}",String::from_utf8_lossy(&out.stderr));out.stdout
    };
    let source: PathBuf = serde_json::from_slice(&original("seed",&fixture.root)).unwrap();
    let legacy_source: PathBuf = serde_json::from_slice(&original("seed-legacy",&fixture.root)).unwrap();
    for (name, source, edit, legacy) in [
        ("migrate-appearance", &source, false, false),
        ("preserve-appearance-edit", &source, true, false),
        ("migrate-original-appearance", &legacy_source, false, true),
    ] {
        let read_values = if legacy { "read-legacy-values" } else { "read" };
        let destination=fixture.root.join(name);
        drop(fixture.create(name).unwrap());
        let review=review_local_migration_source(source).unwrap();
        assert_eq!(review.choices().len(),1);
        assert!(review.choices()[0].detail.contains("Enter to send off"));
        if !legacy {
            assert!(review.choices()[0].detail.contains("Automatic file previews off, completion notifications on, attention notifications on, notification sound on."));
        }
        let choices=vec![review.choices()[0].id.clone()];
        let plan=prepare_local_migration_from_review(review,&destination).unwrap();
        let committed=plan.commit(&choices).unwrap();
        assert_eq!(committed.profile_path,destination);
        let roots=open_existing_migration_profile(&destination).unwrap();
        let (data,_)=roots.work_rehome_paths().unwrap();
        let file=PathBuf::from(&data).join("settings-local-storage.json");
        original(read_values,Path::new(&data));
        let saved=SavedAppearance::read(roots.profile.clone()).unwrap();
        assert_eq!(saved.value.theme,"light");
        assert_eq!(saved.value.font,"mono");
        assert_eq!(saved.value.auto_preview_files,legacy);
        assert_eq!(saved.value.notify_completion,!legacy);
        assert_eq!(saved.value.notify_attention,!legacy);
        assert_eq!(saved.value.notification_sound,!legacy);
        assert_eq!(saved.value.chat_defaults.approval,"ask");
        assert!(!saved.value.enter_to_send && !saved.value.show_predictions);
        let export_parent = fixture.root.join(format!("exports-{name}"));
        fs::create_dir(&export_parent).unwrap();
        let folder = crate::windows_services::PreferencesExportFolder::for_fixture(&export_parent).unwrap();
        assert!(saved.export_portable(&folder, || false).is_err());
        assert_eq!(fs::read_dir(&export_parent).unwrap().count(), 0);
        if edit {
            let mut next=saved.value.clone();
            next.theme="system".into();
            saved.save(&next).unwrap();
            assert!(saved.export_portable(&folder, || true).is_err());
            assert_eq!(fs::read_dir(&export_parent).unwrap().count(), 0);
        } else {
            let exported = saved.export_portable(&folder, || true).unwrap();
            let id = exported.strip_prefix("MuseBench-Preferences-").unwrap();
            let selected = export_parent.join(&exported);
            original(read_values, &selected.join("stages").join(id).join("data"));
            let opened = review_local_migration_source(&selected).unwrap();
            assert_eq!(opened.choices().len(), 1);
            assert_eq!(opened.choices()[0].id, choices[0]);
        }
        drop(saved);drop(roots);
        assert!(prepare_local_migration_from_review(review_local_migration_source(source).unwrap(), &destination).is_err());
        if edit {
            let changed=fs::read(&file).unwrap();
            assert!(prepare_local_rollback(&destination).is_err());
            assert_eq!(fs::read(file).unwrap(),changed);
        } else {
            prepare_local_rollback(&destination).unwrap().commit().unwrap();
            assert!(!file.exists());
        }
    }
}
