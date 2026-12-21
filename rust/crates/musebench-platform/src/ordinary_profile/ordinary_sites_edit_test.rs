#[test]
fn ordinary_sites_native_edit_publishes_the_reviewed_bundle_and_index() {
    use sha2::{Digest, Sha256};
    use std::process::Command;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-text-edit").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    // The production worker resolves its held volume path to Node's DOS spelling
    // before opening Sites. Keep both identities pinned in this direct fixture.
    let directory = fixture
        .root
        .join("sites-text-edit")
        .join("source-data")
        .join("sites");
    drop(ordinary_sites_owner::OrdinarySitesOwner::open(roots.clone()).unwrap());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let fixture_script = r#"import{createSitesService}from'./src/sites/index.mjs';
import{replaceSiteFile}from'./src/sites/files.mjs';import{readFile}from'node:fs/promises';import path from'node:path';import assert from'node:assert/strict';
const[mode,dataDir,id]=process.argv.slice(1);const service=await createSitesService({dataDir});
try{
if(mode==='seed'){let first=await service.dispatch({type:'create',title:'Native saved text test',template:'blank'});assert.equal(first.error,null);
first=await service.dispatch({type:'saveVersion',label:'Initial content'});assert.equal(first.error,null);
const old=first.site.draftHash,id=first.site.id,before=JSON.parse(await readFile(path.join(dataDir,'bundles',id+'-'+old+'.json')));
const next=replaceSiteFile(before,'styles.css','/* edited 🧭 */');const library=JSON.parse(await readFile(path.join(dataDir,'library.json')));
library.sites[0].item.draftHash=next.hash;library.sites[0].item.updatedAt='2026-12-01T00:00:00.000Z';
console.log(JSON.stringify({id,old,hash:next.hash,bundle:JSON.stringify(next),library:JSON.stringify(library)}));}
else{const state=service.getState();assert.equal(state.error,null);assert.equal(state.activeId,id);assert.equal(state.versions.length,1);
assert.equal(state.versions[0].label,'Initial content');assert.equal((await service.readFile('styles.css')).text,'/* edited 🧭 */');}
}finally{await service.close();}"#;
    let node = |mode: &str, id: &str| {
        roots.revalidate().unwrap();
        assert_eq!(
            identity(&open_dir(&directory)),
            identity(&open_dir(&roots.data_dir().join("sites")))
        );
        let output = Command::new("node")
            .current_dir(&repo)
            .args(["--input-type=module", "-e", fixture_script, mode])
            .arg(&directory)
            .arg(id)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let original: serde_json::Value = serde_json::from_slice(&node("seed", "")).unwrap();
    let s = |key: &str| original[key].as_str().unwrap();
    let mut owner = ordinary_sites_owner::OrdinarySitesOwner::open(roots.clone()).unwrap();
    let old = owner.bundle_bytes(s("id"), s("old")).unwrap().unwrap();
    let before = owner.library_bytes().unwrap().unwrap();
    let write = |owner: &mut ordinary_sites_owner::OrdinarySitesOwner,
                 bundle_digest: [u8; 32],
                 library_digest: [u8; 32]| {
        owner.save_edit(
            s("id"),
            s("old"),
            bundle_digest,
            library_digest,
            s("hash"),
            s("bundle").as_bytes(),
            s("library").as_bytes(),
        )
    };
    let hash = |data: &[u8]| -> [u8; 32] { Sha256::digest(data).into() };
    assert!(write(&mut owner, [0; 32], hash(&before)).is_err());
    assert!(write(&mut owner, hash(&old), [0; 32]).is_err());
    assert_eq!(owner.library_bytes().unwrap().unwrap(), before);
    assert!(owner.bundle_bytes(s("id"), s("hash")).unwrap().is_none());
    assert_eq!(
        write(&mut owner, hash(&old), hash(&before)).unwrap(),
        hash(s("bundle").as_bytes())
    );
    assert!(write(&mut owner, hash(&old), hash(&before)).is_err());
    assert_eq!(owner.bundle_bytes(s("id"), s("old")).unwrap().unwrap(), old);
    drop(owner);
    node("confirm", s("id"));
}

#[test]
fn ordinary_sites_native_creation_and_version_reopen_after_publishing() {
    use sha2::{Digest, Sha256};
    use std::process::{Command, Stdio};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-create").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let dir = fixture.root.join("sites-create/source-data/sites");
    let mut owner = ordinary_sites_owner::OrdinarySitesOwner::open(roots.clone()).unwrap();
    assert_eq!(
        identity(&open_dir(&dir)),
        identity(&open_dir(&roots.data_dir().join("sites")))
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let id = "3249e85a-6ac1-4188-8c80-6bd9f194d941";
    let ver = "17efdf29-d928-4734-9974-076986e4ab6f";
    let input = r#"import{starterSite}from'./src/sites/files.mjs';const b=starterSite('landing','Directory fixture','');console.log(JSON.stringify(b));"#;
    let output = Command::new("node")
        .args(["--input-type=module", "-e", input])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(output.status.success());
    let bundle = String::from_utf8(output.stdout).unwrap();
    let bundle = bundle.trim_end().as_bytes();
    let b: serde_json::Value = serde_json::from_slice(bundle).unwrap();
    let hash = b["hash"].as_str().unwrap();
    let now = "2026-12-01T00:00:00.000Z";
    let mut lib = serde_json::json!({"version":1,"activeId":id,"teamId":null,"sites":[{"item":{"id":id,"title":"Directory fixture","description":"","slug":"directory-fixture-3249e85a","createdAt":now,"updatedAt":now,"source":"starter","draftHash":hash,"liveVersionId":null,"url":null,"remoteId":null,"remoteName":null,"status":"draft"},"versions":[],"remote":null,"pending":null}]});
    let bytes = serde_json::to_vec(&lib).unwrap();
    owner.create_site(id, hash, None, bundle, &bytes).unwrap();
    assert!(owner.create_site(id, hash, None, bundle, &bytes).is_err());
    lib["sites"][0]["versions"] = serde_json::json!([{"id":ver,"number":1,"label":"Baseline","createdAt":now,"hash":hash,"fileCount":2,"bytes":b["totalBytes"],"deployId":null,"status":"saved"}]);
    let next = serde_json::to_vec(&lib).unwrap();
    owner
        .save_edit(
            id,
            hash,
            Sha256::digest(bundle).into(),
            Sha256::digest(&bytes).into(),
            hash,
            &[],
            &next,
        )
        .unwrap();
    assert_eq!(owner.bundle_bytes(id, hash).unwrap().unwrap(), bundle);
    drop(owner);
    let inspect = r#"import{createSitesService}from'./src/sites/index.mjs';import assert from'node:assert/strict';const[d,id,v]=process.argv.slice(1);
const s=await createSitesService({dataDir:d});try{const r=s.getState();assert.equal(r.error,null);assert.equal(r.activeId,id);assert.equal(r.versions[0].id,v);
assert.equal(r.versions[0].hash,r.site.draftHash);assert.match((await s.readFile('index.html')).text,/<h1>Directory fixture<\/h1>/);}finally{await s.close();}"#;
    assert!(Command::new("node")
        .args(["--input-type=module", "-e", inspect])
        .arg(dir)
        .args([id, ver])
        .stdin(Stdio::null())
        .current_dir(repo)
        .status()
        .unwrap()
        .success());
}
