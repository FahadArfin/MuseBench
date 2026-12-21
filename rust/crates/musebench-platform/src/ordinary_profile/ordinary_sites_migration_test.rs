#[test]
fn sites_migration_native_history_reopens_and_rolls_back() {
    use super::super::generation_history::SitesGenerationOwner;
    use crate::ordinary_profile::open_existing_migration_profile;
    use crate::storage::{
        prepare_local_migration_from_review, prepare_local_rollback, review_local_migration_source,
    };
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    let fixture = Fixture::new();
    let source_profile = Arc::new(fixture.create("sites-migration-native-source").unwrap());
    let source_dir = source_profile.data_dir().join("source-data");
    let source_roots = OrdinarySourceRoots::prepare(source_profile.clone()).unwrap();
    drop(ordinary_sites_owner::OrdinarySitesOwner::open(source_roots.clone()).unwrap());
    // Create the original saved Sites library and one static draft without
    // configuring a generation runtime or any hosting account.
    let script = r#"
import assert from 'node:assert/strict';
import {createSitesService} from './src/sites/index.mjs';
import {realpath,mkdir,writeFile} from 'node:fs/promises';
import {bundleFromFiles} from './src/sites/files.mjs';
import path from 'node:path';
const dataDir=await realpath(process.argv[1]);
const parent=await realpath('artifacts/p3-ordinary-profile-tests');
assert.match(path.relative(parent,dataDir),/^a2-[0-9a-f]{32}[\\/]sites-migration-native-source[\\/]source-data[\\/]sites$/i);
const input=path.resolve(process.argv[2]);
assert.match(path.relative(parent,input),/^a2-[0-9a-f]{32}[\\/]sites-fixture-input$/i);
await mkdir(input);
await mkdir(path.join(input,'assets'));
await writeFile(path.join(input,'index.html'),'<p>Local fixture</p>');
await writeFile(path.join(input,'assets','🧭 café.png'),Buffer.from([0,255,17,128]));
await writeFile(path.join(input,'styles.css'),'/* Imported */');
for(const paths of [['index.html','a.css','A.css'],['index.html','a.css','a.css/b.css'],['index.html','cafe\u0301.css']])
  assert.throws(()=>bundleFromFiles(paths.map(path=>({path,data:''}))));
assert.throws(()=>bundleFromFiles([{path:'index.html',data:''},{path:'big.png',data:Buffer.alloc(5242881)}]));
assert.throws(()=>bundleFromFiles([{path:'index.html',data:''},...Array.from({length:200},(_,i)=>({path:`a${i}.css`,data:''}))]));
const service=await createSitesService({dataDir});
try {
  const made=await service.dispatch({type:'create',title:'Migration fixture',description:'Offline only',template:'blank'});
  assert.equal(made.error,null);
  const id=made.site.id;
  await service.importFolder(input,{replaceId:id});
  assert.equal(service.getState().error,null);
  const edited=await service.dispatch({type:'saveFile',path:'styles.css',text:'/* Migration 🧭 café */'});
  assert.equal(edited.error,null);
  const saved=await service.dispatch({type:'saveVersion',label:'Unicode asset'});
  assert.equal(saved.error,null);
  const changed=await service.dispatch({type:'saveFile',path:'styles.css',text:'/* Unsnapshotted draft */'});
  assert.equal(changed.error,null);
  assert.notEqual(changed.site.draftHash,saved.site.draftHash);
  console.log(JSON.stringify({id,hash:changed.site.draftHash,version:saved.versions[0].id,savedHash:saved.site.draftHash}));
} finally { await service.close(); }
"#;
    let seeded = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script])
        .arg(source_dir.join("sites"))
        .arg(fixture.root.join("sites-fixture-input"))
        .output()
        .unwrap();
    assert!(
        seeded.status.success(),
        "{}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let seeded: Value = serde_json::from_slice(&seeded.stdout).unwrap();
    let site = seeded["id"].as_str().unwrap();
    let draft = seeded["hash"].as_str().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(30);

    let mut native = SitesGenerationOwner::open(source_profile.clone()).unwrap();
    let prompt = native
        .begin(
            site,
            "Migration fixture",
            "Improve the site.",
            "Managed writer instructions: Improve the site.",
            deadline(),
        )
        .unwrap();
    native
        .finish(
            site,
            &prompt,
            "completed",
            Some("Saved the local fixture."),
            deadline(),
        )
        .unwrap();
    let (_, mappings) = native.read_manifest().unwrap();
    let association = mappings.record(site).unwrap();
    let project = association.project_id.clone();
    let task = association.task_id.clone();
    drop(native);

    let database_relative = "sites/generation/controller/musebench.sqlite";
    let package = fs::read(
        source_profile
            .data_dir()
            .join("projects")
            .join("sites")
            .join(format!("site-{site}"))
            .join("package.json"),
    )
    .unwrap();
    let package_hash = format!("{:x}", Sha256::digest(&package));
    let source_object = format!("sites/generation/controller/source-objects/{package_hash}");
    assert_eq!(fs::read(source_dir.join(&source_object)).unwrap(), package);
    let bundle = format!("sites/bundles/{site}-{draft}.json");

    let snapshot = format!("sites/bundles/{site}-{}.json", seeded["savedHash"].as_str().unwrap());
    let paths = [
        snapshot.as_str(),
        "sites/library.json",
        "sites/generation/manifest.json",
        database_relative,
        source_object.as_str(),
        bundle.as_str(),
    ];
    let originals: Vec<_> = paths
        .iter()
        .map(|path| (*path, fs::read(source_dir.join(path)).unwrap()))
        .collect();
    // Exercise the actual exporter before and during publication. A revoked
    // owner must never produce a receipt, and a partial destination must not
    // alter the source or prevent a subsequent fresh export.
    let cancelled_parent = fixture.root.join("sites-export-cancelled");
    fs::create_dir(&cancelled_parent).unwrap();
    let cancelled_folder = crate::windows_services::SitesExportFolder::for_fixture(&cancelled_parent).unwrap();
    assert!(crate::ordinary_profile::export_portable_sites(
        source_profile.clone(), &cancelled_folder, || false, deadline()
    ).is_err());
    assert_eq!(fs::read_dir(&cancelled_parent).unwrap().count(), 0);

    fn contains_file(path: &Path) -> bool {
        fs::read_dir(path).unwrap().any(|entry| {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            kind.is_file() || (kind.is_dir() && contains_file(&entry.path()))
        })
    }
    let partial_parent = fixture.root.join("sites-export-interrupted");
    fs::create_dir(&partial_parent).unwrap();
    let partial_folder = crate::windows_services::SitesExportFolder::for_fixture(&partial_parent).unwrap();
    let result = crate::ordinary_profile::export_portable_sites(
        source_profile.clone(), &partial_folder,
        || !contains_file(&partial_parent), deadline()
    );
    assert!(result.is_err());
    let partial_root = fs::read_dir(&partial_parent).unwrap().next().unwrap().unwrap().path();
    assert!(contains_file(&partial_root));
    assert!(!partial_root.join("migration-fixture.json").exists());
    for (path, expected) in &originals {
        assert_eq!(&fs::read(source_dir.join(path)).unwrap(), expected);
    }
    drop(partial_folder);
    drop(cancelled_folder);
    let parent = fixture.root.join("sites-export-parent");
    fs::create_dir(&parent).unwrap();
    let folder = crate::windows_services::SitesExportFolder::for_fixture(&parent).unwrap();
    let relative = crate::ordinary_profile::export_portable_sites(
        source_profile.clone(),
        &folder,
        || true,
        deadline(),
    )
    .unwrap();
    let stage = parent.join(relative);
    assert!(stage.starts_with(&parent));
    let destination = fixture.root.join("sites-migration-destination");
    drop(fixture.create("sites-migration-destination").unwrap());
    let review = review_local_migration_source(&stage).unwrap();
    assert!(
        review
            .choices()
            .iter()
            .any(|choice| choice.id == "sites-local")
    );
    let committed = prepare_local_migration_from_review(review, &destination)
        .unwrap()
        .commit(&["sites-local".into()])
        .unwrap();
    assert_eq!(committed.profile_path, destination);
    let migrated = destination.join("source-data");
    let migrated_workspace = destination
        .join("projects")
        .join("sites")
        .join(format!("site-{site}"));
    assert_eq!(
        fs::read(migrated_workspace.join("package.json")).unwrap(),
        package
    );
    assert_eq!(fs::read(migrated.join(&source_object)).unwrap(), package);
    assert_eq!(
        fs::read(migrated.join(&bundle)).unwrap(),
        fs::read(source_dir.join(&bundle)).unwrap()
    );
    let roots = open_existing_migration_profile(&destination).unwrap();
    let owner = SitesGenerationOwner::open(roots.profile.clone()).unwrap();
    let (_, mappings) = owner.read_manifest().unwrap();
    let mapping = mappings.record(site).unwrap();
    assert_eq!(mapping.project_id, project);
    assert_eq!(mapping.task_id, task);
    let transcript = owner
        .read_transcript(&mappings, site, deadline())
        .unwrap()
        .unwrap();
    assert_eq!(transcript["id"], task);
    assert!(
        transcript["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| { message["id"] == prompt && message["text"] == "Improve the site." })
    );
    assert!(
        transcript["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["text"] == "Saved the local fixture.")
    );
    assert!(
        transcript["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["promptId"] == prompt
                && run["prompt"] == "Improve the site."
                && run["status"] == "completed")
    );
    drop(owner);
    drop(roots);
    // Inspect the version independently of the newer draft without mutating the rollback target.
    let library: Value = serde_json::from_slice(&fs::read(migrated.join("sites/library.json")).unwrap()).unwrap();
    let version = &library["sites"][0]["versions"][0];
    assert_eq!(version["id"], seeded["version"]);
    assert_eq!(version["hash"], seeded["savedHash"]);
    assert_eq!(version["label"], "Unicode asset");
    let saved = fs::read(migrated.join(&snapshot)).unwrap();
    assert_eq!(saved, fs::read(source_dir.join(&snapshot)).unwrap());
    let bundle_data: Value = serde_json::from_slice(&saved).unwrap();
    let css = bundle_data["files"].as_array().unwrap().iter()
        .find(|file| file["path"] == "styles.css").unwrap();
    use base64::Engine as _;
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(css["data"].as_str().unwrap()).unwrap(),
        "/* Migration 🧭 café */".as_bytes());
    let image = bundle_data["files"].as_array().unwrap().iter()
        .find(|file| file["path"] == "assets/🧭 café.png").unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(image["data"].as_str().unwrap()).unwrap(),
        [0, 255, 17, 128]);

    // No target write after opening the transcript: the same retained output
    // identities must be removable via the ordinary rollback procedure.
    prepare_local_rollback(&destination)
        .unwrap()
        .commit()
        .unwrap();
    assert!(!migrated_workspace.exists());
    assert!(!migrated.join(database_relative).exists());
    assert!(!migrated.join(&source_object).exists());
    for (path, expected) in originals {
        assert_eq!(fs::read(source_dir.join(path)).unwrap(), expected);
    }
    drop(source_roots);
    drop(source_profile);
}
