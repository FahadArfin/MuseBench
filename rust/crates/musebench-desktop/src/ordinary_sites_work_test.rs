use super::*;

#[test]
fn worker_free_sites_copies_four_original_work_artifacts_with_original_html() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let fixture = fixture_directory(&repo);
    fs::create_dir(&fixture).unwrap();
    let directory = fixture.join("cold-legacy");
    let mut initial = LocalSitesActor::new(open_test_profile(&directory, "--new-native-data-dir"));
    let request = |a: &LocalSitesActor, p: Value| {
        a.request(p)
            .unwrap()
            .0
            .recv_timeout(Duration::from_secs(45))
            .unwrap()
    };
    request(&initial, json!({"operation":"list"})).unwrap();
    let starter = request(
        &initial,
        json!({"operation":"create","revision":null,"title":"Preserved local site"}),
    )
    .unwrap();
    initial.release();
    drop(initial);
    let seeded = Command::new("node")
        .current_dir(&repo)
        .arg("test/fixtures/native-work-cold-legacy.mjs")
        .arg(&directory)
        .arg("seed")
        .output()
        .unwrap();
    assert!(
        seeded.status.success(),
        "{}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let originals: Value = serde_json::from_slice(&seeded.stdout).unwrap();
    let mut actor =
        LocalSitesActor::new(open_test_profile(&directory, "--existing-native-data-dir"));
    let mut revision = starter["revision"].clone();
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    assert_eq!(list["revision"], revision);
    let sources = request(&actor, json!({"operation":"workSources","cursor":null})).unwrap();
    let mut receipts = vec![];
    for original in originals.as_array().unwrap() {
        let id = original["id"].as_str().unwrap();
        let reviewed = request(
            &actor,
            json!({"operation":"workReview","id":id,"revision":revision}),
        )
        .unwrap();
        assert!(sources["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id && r["kind"] == reviewed["kind"]));
        assert_eq!(reviewed["digest"], original["hash"]);
        let copy =
            json!({"operation":"workCopy","id":id,"revision":revision,"digest":reviewed["digest"]});
        if receipts.is_empty() {
            // The source annotation changed after the user reviewed the artifact.
            let cache = directory
                .join("source-data/work/artifacts")
                .join(format!("{id}.json"));
            let workspace = directory
                .join("new-projects/musebench-native-workspaces")
                .join(format!("work-{id}/work-artifact.json"));
            let bytes = fs::read(&cache).unwrap();
            let work_bytes = fs::read(&workspace).unwrap();
            let mut changed: Value = serde_json::from_slice(&bytes).unwrap();
            changed["summary"] = json!("Changed after review");
            let updated = serde_json::to_vec(&changed).unwrap();
            fs::write(&cache, &updated).unwrap();
            fs::write(&workspace, &updated).unwrap();
            assert!(request(&actor, copy.clone()).is_err());
            assert_eq!(
                request(&actor, json!({"operation":"list"})).unwrap()["revision"],
                revision
            );
            fs::write(cache, bytes).unwrap();
            fs::write(workspace, work_bytes).unwrap();
            request(
                &actor,
                json!({"operation":"workReview","id":id,"revision":revision}),
            )
            .unwrap();
        }
        let site = request(&actor, copy).unwrap();
        revision = site["revision"].clone();
        receipts
            .push(json!({"source":id,"site":site["item"]["id"],"hash":site["item"]["draftHash"]}));
    }
    actor.release();
    drop(actor);
    let verify = r#"import assert from 'node:assert/strict';import path from 'node:path';import{readFile}from'node:fs/promises';
import{renderArtifactHtml}from'./src/shared/work-artifacts.mjs';import{createSitesService}from'./src/sites/index.mjs';import{bundleFromFiles}from'./src/sites/files.mjs';
const [profile,copies]=process.argv.slice(1),data=path.join(profile,'source-data');const service=await createSitesService({dataDir:path.join(data,'sites')});
try{const original=service.getState();assert.equal(original.error,null);assert.equal(original.items.length,5);assert.ok(original.items.some(s=>s.title==='Preserved local site'));
// The public Electron release exposes selection through dispatch. It saves the
// active ID in this disposable profile after the native actor has shut down.
for(const row of JSON.parse(copies)){
const state=typeof service.selectLocalRead==='function'
  ? await service.selectLocalRead(row.site)
  : await service.dispatch({type:'select',id:row.site});
assert.equal(state.error,null);const site=state.site;
assert.equal(site.id,row.site);assert.equal(site.source,'work');assert.equal(site.description,'Published from a private Work artifact.');
const html=(await service.readFile('index.html')).text,nonce=html.match(/<script nonce="([a-f0-9]{32})">/)[1];Object.defineProperty(globalThis.crypto,'randomUUID',{value:()=>nonce,configurable:true});
const artifact=JSON.parse(await readFile(path.join(data,'work','artifacts',row.source+'.json')));
const expected=renderArtifactHtml(artifact,{theme:'light',exportMode:true});
if(html!==expected){let i=0;while(html[i]===expected[i])i++;assert.fail(artifact.kind+' changed at '+i+': '+JSON.stringify([html.slice(Math.max(0,i-45),i+80),expected.slice(Math.max(0,i-45),i+80)]));}
const bundle=bundleFromFiles([{path:'index.html',data:expected}]);assert.equal(bundle.hash,row.hash);assert.equal(site.draftHash,row.hash);assert.equal(site.title,artifact.title.trim());}}finally{await service.close();}"#;
    let checked = Command::new("node")
        .current_dir(&repo)
        .args(["--input-type=module", "-e", verify])
        .arg(&directory)
        .arg(serde_json::to_string(&receipts).unwrap())
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
}
