use super::*;
use musebench_platform::ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim};
use std::{fs, path::Path, process::Command};

#[test]
fn worker_free_sites_edits_original_profile_and_preserves_versions_on_cold_reopen() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory=fixture_directory(&repo);
    let open=|flag:&str|open_test_profile(&directory,flag);
    let request = |actor: &LocalSitesActor, params: Value| {
        actor
            .request(params)
            .unwrap()
            .0
            .recv_timeout(Duration::from_secs(35))
            .unwrap()
    };
    let sites = directory.join("source-data/sites");
    let mut actor = LocalSitesActor::new(open("--new-native-data-dir"));
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    assert_eq!(list["items"], json!([]));
    assert!(!sites.exists());
    let created = request(
        &actor,
        json!({"operation":"create","revision":null,"template":"landing","title":"Native landing"}),
    )
    .unwrap();
    actor.release();
    drop(actor);

    let node = |mode: &str, id: &str| {
        let source = r#"import{createSitesService}from'./src/sites/index.mjs';
import{readFile}from'node:fs/promises';import path from'node:path';import assert from'node:assert/strict';
const [dataDir,mode,id]=process.argv.slice(1),s=await createSitesService({dataDir});
try{if(mode==='seed'){assert.equal(s.getState().site.id,id);let first=await s.dispatch({type:'create',title:'Original seed',template:'portfolio'});assert.equal(first.error,null);
first=await s.dispatch({type:'saveVersion',label:'Original version'});assert.equal(first.error,null);console.log(JSON.stringify({id:first.site.id,version:first.versions[0].id}));}
else{const state=s.getState();assert.equal(state.error,null);assert.equal(state.site.id,id);assert.equal((await s.readFile('styles.css')).text,'/* Rust desktop */');
const settings=state.items.find(s=>s.title==='Renamed local site');assert.ok(settings);assert.equal(settings.description,'Native local settings');assert.equal(settings.slug,'native-studio-address');assert.notEqual(settings.id,id);
assert.deepEqual(state.versions.map(v=>v.label),['Native version','Original version']);assert.notEqual(state.versions[0].hash,state.versions[1].hash);
const lib=JSON.parse(await readFile(path.join(dataDir,'library.json')));assert.equal(lib.sites.length,2);console.log(JSON.stringify(state.versions.map(v=>v.id)));}}
finally{await s.close();}"#;
        let output = Command::new("node")
            .current_dir(&repo)
            .args(["--input-type=module", "-e", source])
            .arg(&sites)
            .args([mode, id])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let seed = node("seed", created["item"]["id"].as_str().unwrap());
    let mut actor = LocalSitesActor::new(open("--existing-native-data-dir"));
    // A local selection need not be the persisted active site. Update its
    // settings while its CSS file is open and preserve the other site's history.
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    assert_eq!(list["activeId"], seed["id"]);
    let target = &created["item"];
    let selected=request(&actor,json!({"operation":"open","revision":list["revision"],"id":target["id"],"draftHash":target["draftHash"],"file":"styles.css"})).unwrap();
    assert_eq!(selected["file"], "styles.css");
    let before: Value =
        serde_json::from_slice(&fs::read(sites.join("library.json")).unwrap()).unwrap();
    let params = json!({"operation":"updateMetadata","revision":list["revision"],"id":target["id"],"draftHash":target["draftHash"],"title":"Renamed local site","description":"Native local settings","slug":"native-studio-address"});
    let mut invalid = params.clone();
    invalid["title"] = json!("\u{feff}leading space");
    assert!(request(&actor, invalid).is_err());
    assert!(selected["localSlug"].as_str().unwrap().starts_with("native-landing-"));
    let mut invalid_slug = params.clone();
    invalid_slug["slug"] = json!("Not a local address");
    assert!(request(&actor, invalid_slug).is_err());
    let settings = request(&actor, params.clone()).unwrap();
    assert_eq!(settings["localSlug"], "native-studio-address");
    assert_eq!(settings["file"], selected["file"]);
    assert_eq!(settings["text"], selected["text"]);
    assert!(request(&actor, params).is_err());
    let mut after: Value =
        serde_json::from_slice(&fs::read(sites.join("library.json")).unwrap()).unwrap();
    let row = before["sites"]
        .as_array()
        .unwrap()
        .iter()
        .position(|r| r["item"]["id"] == target["id"])
        .unwrap();
    for field in ["title", "description", "slug", "updatedAt"] {
        after["sites"][row]["item"][field] = before["sites"][row]["item"][field].clone();
    }
    assert_eq!(after, before);
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    assert_eq!(list["revision"], settings["revision"]);
    let item = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == seed["id"])
        .unwrap();
    let id = &item["id"];
    let hash = &item["draftHash"];
    let rev = &list["revision"];
    let selected = request(
        &actor,
        json!({"operation":"open","id":id,"draftHash":hash,"revision":rev}),
    )
    .unwrap();
    assert_eq!(selected["file"], "index.html");
    let files = request(
        &actor,
        json!({"operation":"files","id":id,"draftHash":hash,"revision":rev,"offset":0}),
    )
    .unwrap();
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "styles.css")
    );
    let page=request(&actor,json!({"operation":"openFile","id":id,"draftHash":hash,"revision":rev,"file":"styles.css","pageId":files["pageId"]})).unwrap();
    assert_eq!(page["file"], "styles.css");
    let change = json!({"operation":"save","id":id,"draftHash":hash,"revision":rev,"file":"styles.css","text":"/* Rust desktop */"});
    let edited = request(&actor, change.clone()).unwrap();
    assert!(request(&actor, change).is_err());
    let version=request(&actor,json!({"operation":"saveVersion","id":id,"draftHash":edited["item"]["draftHash"],"revision":edited["revision"],"label":"Native version","expectedLatest":seed["version"]})).unwrap();
    let current = &version["versions"][0];
    let old=request(&actor,json!({"operation":"versionRead","id":id,"draftHash":edited["item"]["draftHash"],"revision":version["revision"],"versionId":seed["version"],"versionHash":hash,"file":"styles.css"})).unwrap();
    assert_ne!(old["text"], "/* Rust desktop */");
    assert_eq!(old["present"], true);
    assert!(actor.request(json!({"operation":"previewOpen"})).is_err());
    // A separate original-compatible settings envelope belongs to this selected site.
    let setup_fixture=|action:&str|{
        let out=Command::new("node").current_dir(&repo).arg("test/fixtures/native-sites-launch-preferences.mjs")
            .arg(action).arg(&directory).arg(id.as_str().unwrap()).arg(current["id"].as_str().unwrap()).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    };
    let selection=(id.as_str().unwrap().to_owned(),version["revision"].as_str().unwrap().to_owned(),edited["item"]["draftHash"].as_str().unwrap().to_owned());
    let setup=|next|actor.launch_setup(selection.clone(),next).unwrap().0.recv_timeout(Duration::from_secs(10)).unwrap();
    setup_fixture("seed");
    let initial=setup(None).unwrap();
    assert_eq!(initial["value"]["versionId"],"removed-version");
    assert_eq!(initial["versions"][0]["id"],current["id"]);
    setup_fixture("change");
    let next=musebench_platform::ordinary_profile::SiteLaunchPreferences{audience:"public".into(),domain:"  LaUnCh.Example.COM  ".into(),discoverable:true,version_id:current["id"].as_str().unwrap().into()};
    assert!(matches!(setup(Some(next.clone())),Err(HostError::Conflict)));
    let changed=setup(None).unwrap();
    assert_eq!(changed["warning"],true);
    assert_eq!(changed["value"]["audience"],"private");
    let mut invalid=next.clone();invalid.domain="https://wrong.example/path".into();
    assert!(matches!(setup(Some(invalid)),Err(HostError::Rejected)));
    let mut private=next.clone();private.audience="unlisted".into();
    assert_eq!(setup(Some(private)).unwrap()["value"]["discoverable"],false);
    let saved=setup(Some(next)).unwrap();
    assert_eq!(saved["value"]["domain"],"launch.example.com");
    setup_fixture("verify");
    actor.release();
    drop(actor);
    assert_eq!(
        node("confirm", id.as_str().unwrap()),
        json!([current["id"], seed["version"]])
    );
    assert!(fs::metadata(sites.join("library.json")).unwrap().len() > 0);
}

pub(super) fn fixture_directory(repo:&Path)->std::path::PathBuf{
    let artifacts = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| repo.join("artifacts"));
    // Ordinary launch accepts absolute DOS paths, including when Cargo was
    // configured using forward slashes or a checkout-relative artifacts path.
    let base = fs::canonicalize(&artifacts).unwrap();
    let base = base.to_str().unwrap();
    Path::new(base.strip_prefix(r"\\?\").unwrap_or(base)).join(format!(
        "ordinary-sites-{}",
        sites_edit::native_id().unwrap()
    ))
}
pub(super) fn open_test_profile(directory:&Path,flag:&str)->Arc<OrdinaryProfile>{
        let intent = OrdinaryLaunchIntent::parse(
            &[
                "--ordinary-code".into(),
                flag.into(),
                directory.to_str().unwrap().into(),
            ],
            UnverifiedOwnerClaim {
                generation: Some("sites-test"),
                capability: Some(&"1".repeat(64)),
            },
        )
        .unwrap();
        Arc::new(
            if flag == "--new-native-data-dir" {
                OrdinaryProfile::create(intent.profile_request(), intent.scope())
            } else {
                OrdinaryProfile::open_existing(intent.profile_request(), intent.scope())
            }
            .unwrap(),
        )
}


#[test]
fn worker_free_sites_folder_import_replaces_draft_and_original_reopens_versions(){
    use crate::platform_runtime::choose_site_directory;
    let repo=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory=fixture_directory(&repo);
    let profile=open_test_profile(&directory,"--new-native-data-dir");
    let sites=directory.join("source-data/sites");
    let inputs=directory.with_extension("chosen-folders");
    let input=inputs.join("Chosen site");
    let replacement=inputs.join("Replacement");
    fs::create_dir_all(input.join("assets")).unwrap();
    fs::create_dir_all(&replacement).unwrap();
    fs::write(input.join("index.html"),"<h1>Original 🧭</h1>").unwrap();
    fs::write(input.join("assets").join("café.png"),[0,255,3,4]).unwrap();
    fs::write(replacement.join("index.html"),"<h1>Replacement</h1>").unwrap();
    fs::write(replacement.join("styles.css"),"h1 { color: blue }").unwrap();
    let js=|mode:&str,id:&str,version:&str|{
        let script=r#"import assert from 'node:assert/strict';import path from 'node:path';import {readFile}from'node:fs/promises';
import{createSitesService}from'./src/sites/index.mjs';import{collectSite}from'./src/sites/files.mjs';
const [mode,dataDir,input,replacement,id,version]=process.argv.slice(1);const service=await createSitesService({dataDir});
try { if(mode==='seed'){const state=await service.dispatch({type:'create',title:'Untouched sibling',template:'blank'});assert.equal(state.error,null);console.log(JSON.stringify(state.site));}
else{const state=service.getState(),a=await collectSite(input),b=await collectSite(replacement);assert.equal(state.error,null);assert.equal(state.site.id,id);assert.equal(state.site.title,path.basename(input));assert.equal(state.site.source,'folder');assert.equal(state.site.draftHash,b.hash);
assert.deepEqual(state.files,b.files.map(({path,bytes,sha1,mime})=>({path,bytes,sha1,mime})));assert.deepEqual(state.versions.map(v=>[v.id,v.hash,v.label]),[[version,a.hash,'Before replacing']]);
for(const bundle of [a,b]){const raw=await readFile(path.join(dataDir,'bundles',id+'-'+bundle.hash+'.json'),'utf8');assert.equal(raw,JSON.stringify(bundle));}
assert.equal((await service.readFile('styles.css')).text,'h1 { color: blue }');console.log(JSON.stringify(state.items.find(s=>s.title==='Untouched sibling')));}}
finally{await service.close();}"#;
        let out=Command::new("node").current_dir(&repo).args(["--input-type=module","-e",script,mode])
            .arg(&sites).arg(&input).arg(&replacement).args([id,version]).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let wait=|t:SitesTicket|t.0.recv_timeout(Duration::from_secs(45)).unwrap();
    // Establish the ordinary profile's source roots and Sites directory identity
    // before allowing an original client to add its own pre-existing item.
    let mut initial=LocalSitesActor::new(profile);
    wait(initial.request(json!({"operation":"list"})).unwrap()).unwrap();
    wait(initial.request(json!({"operation":"create","revision":null,"title":"Profile starter"})).unwrap()).unwrap();
    initial.release();
    drop(initial);
    let sibling=js("seed","","");
    let mut actor=LocalSitesActor::new(open_test_profile(&directory,"--existing-native-data-dir"));
    let list=wait(actor.request(json!({"operation":"list"})).unwrap()).unwrap();
    let import=|folder:&Path,revision:&Value,replace:Option<(String,String)>|{
        let (dir,grant,_picker_owner)=choose_site_directory(folder.to_owned());
        wait(actor.import_folder(revision.as_str().map(str::to_owned),replace,dir,grant).unwrap())
    };
    let first=import(&input,&list["revision"],None).unwrap();
    assert_eq!(first["text"],"<h1>Original 🧭</h1>");
    let id=first["item"]["id"].as_str().unwrap();
    let old=first["item"]["draftHash"].as_str().unwrap();
    let version=wait(actor.request(json!({"operation":"saveVersion","id":id,"draftHash":old,"revision":first["revision"],"label":"Before replacing","expectedLatest":null})).unwrap()).unwrap();
    let target=Some((id.to_owned(),old.to_owned()));
    let lib_before=fs::read(sites.join("library.json")).unwrap();
    assert!(import(&replacement,&first["revision"],target.clone()).is_err());
    fs::create_dir(replacement.join(".private")).unwrap();
    assert!(import(&replacement,&version["revision"],target.clone()).is_err());
    fs::remove_dir(replacement.join(".private")).unwrap();
    assert_eq!(fs::read(sites.join("library.json")).unwrap(),lib_before);
    let changed=import(&replacement,&version["revision"],target).unwrap();
    assert_eq!(changed["text"],"<h1>Replacement</h1>");
    assert_eq!(changed["item"]["id"],id);
    assert_eq!(changed["hasStyles"],true);
    actor.release();
    drop(actor);
    assert_eq!(js("check",id,version["versions"][0]["id"].as_str().unwrap()),sibling);
}

#[path="ordinary_sites_work_test.rs"] mod work_copy;

include!("ordinary_sites_file_buffers_test.rs");

#[::core::prelude::v1::test]
fn sites_export_suspension_blocks_replacement_and_preserves_failed_join_fence() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory = fixture_directory(&repo);
    let profile = open_test_profile(&directory, "--new-native-data-dir");
    let mut actor = LocalSitesActor::new(profile);
    let request = |actor: &LocalSitesActor, params: Value| {
        actor.request(params).unwrap().0.recv_timeout(Duration::from_secs(35)).unwrap()
    };
    let initial = request(&actor, json!({"operation":"list"})).unwrap();
    let created = request(&actor, json!({"operation":"create","revision":initial["revision"],"template":"landing","title":"Export fixture"})).unwrap();
    let (worker, first) = actor.begin_export_release().unwrap();
    assert!(worker.unwrap().join().is_ok());
    assert!(actor.request(json!({"operation":"list"})).is_err());
    assert!(actor.begin_export_release().is_err());

    // A cancelled chooser releases the exact owner. A late completion must
    // never release the next suspension or create another worker.
    actor.finish_export_release(&first);
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    assert_eq!(list["items"][0]["id"], created["item"]["id"]);
    let (worker, second) = actor.begin_export_release().unwrap();
    assert!(worker.unwrap().join().is_ok());
    actor.finish_export_release(&first);
    assert!(actor.owns_export_release(&second));
    assert!(actor.request(json!({"operation":"list"})).is_err());
    actor.finish_export_release(&second);

    // Simulate the worker's failed join using the same channel owner that
    // begin_export_release retires. The caller keeps the fence on failure.
    let (send, receive) = mpsc::sync_channel(1);
    let handle = thread::spawn(move || {
        let _receive = receive;
        panic!("synthetic Sites worker failure");
    });
    *actor.channel.get_mut() = Some(LocalChannel { send, handle });
    let (worker, failed) = actor.begin_export_release().unwrap();
    assert!(worker.unwrap().join().is_err());
    assert!(actor.owns_export_release(&failed));
    actor.finish_export_release(&second);
    assert!(actor.request(json!({"operation":"list"})).is_err());
    assert!(actor.begin_export_release().is_err());
}
