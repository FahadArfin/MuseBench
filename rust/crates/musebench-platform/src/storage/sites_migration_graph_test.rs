use super::*;

const SITE: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";
const VERSION_TWO: &str = "33333333-3333-4333-8333-333333333333";
const VERSION_NINE: &str = "44444444-4444-4444-8444-444444444444";
// SHA-256 of the original JS canonical manifest for the synthetic index.html.
const BUNDLE_HASH: &str = "6475095e3b89394391a94eacefae66ef7e9eab06b7068645c07c6c16e586f485";

fn output(destination: String, value: Value) -> MigrationOutputFile {
    let bytes = serde_json::to_vec(&value).unwrap();
    MigrationOutputFile { root: "data", destination, sha256: digest(&bytes), bytes }
}

fn bundle_fixture(site: &str) -> MigrationOutputFile {
    let data = b"<h1>Fixture</h1>";
    output(format!("{BUNDLES}{site}-{BUNDLE_HASH}.json"), json!({
        "files":[{
            "path":"index.html","bytes":16,
            "sha1":"bdd843e292917e21ef2f0a5f40cf96e3fe46b303",
            "mime":"text/html; charset=utf-8","data":STANDARD.encode(data)
        }],
        "hash":BUNDLE_HASH,"totalBytes":16
    }))
}

fn library_fixture() -> Value {
    json!({"version":1,"activeId":SITE,"teamId":null,"sites":[{
        "item":{
            "id":SITE,"title":"Synthetic site","description":"","slug":"synthetic-site",
            "draftHash":BUNDLE_HASH,"status":"draft","liveVersionId":null,
            "url":null,"remoteId":null,"remoteName":null
        },
        "versions":[
            {"id":VERSION_TWO,"number":2,"hash":BUNDLE_HASH,"fileCount":1,"bytes":16},
            {"id":VERSION_NINE,"number":9,"hash":BUNDLE_HASH}
        ],
        "remote":null,"pending":null
    }]})
}

fn deadline() -> Instant { Instant::now()+Duration::from_secs(5) }

#[test]
fn sites_graph_keeps_sparse_shared_versions_and_valid_legacy_orphans() {
    let library = library_fixture();
    let bundle = bundle_fixture(SITE);
    let orphan = bundle_fixture(OTHER);
    assert!(verify(std::slice::from_ref(&orphan),deadline()).unwrap().is_empty());
    let files = [output(LIBRARY.into(),library),bundle,orphan];
    assert_eq!(verify(&files,deadline()).unwrap(),BTreeSet::from([SITE.to_owned()]));

    // A historical empty library need not invent an immutable bundle edge.
    let empty = output(LIBRARY.into(),json!({"version":1,"sites":[]}));
    assert!(verify(&[empty],deadline()).unwrap().is_empty());
}

#[test]
fn sites_graph_rejects_missing_mislabeled_and_corrupt_bundle_references() {
    let library = library_fixture();
    let bundle = bundle_fixture(SITE);
    assert!(verify(&[output(LIBRARY.into(),library.clone())],deadline()).is_err());
    // A valid bundle for another owner cannot satisfy this site's exact edge.
    assert!(verify(&[output(LIBRARY.into(),library.clone()),bundle_fixture(OTHER)],deadline()).is_err());
    let mut missing_version = library.clone();
    missing_version["sites"][0]["versions"][1]["hash"] = json!("a".repeat(64));
    assert!(verify(&[output(LIBRARY.into(),missing_version),bundle.clone()],deadline()).is_err());

    let mut changed = parse(&bundle.bytes).unwrap();
    changed["files"][0]["data"] = json!(STANDARD.encode(b"<h1>Changed</h1>"));
    let changed = output(bundle.destination.clone(),changed);
    // The manifest file digest is valid for these altered bytes, but the
    // internal immutable content address still must match the decoded files.
    assert!(verify(&[output(LIBRARY.into(),library.clone()),changed],deadline()).is_err());
    let mut mislabeled = parse(&bundle.bytes).unwrap();
    mislabeled["hash"] = json!("b".repeat(64));
    assert!(verify(&[output(LIBRARY.into(),library),output(bundle.destination,mislabeled)],deadline()).is_err());
}

#[test]
fn sites_graph_rejects_ambiguous_versions_and_conflicting_metadata() {
    let original = library_fixture();
    let bundle = bundle_fixture(SITE);
    for (field,value) in [
        ("id",json!(VERSION_TWO)),("number",json!(2)),
        ("fileCount",json!(2)),("bytes",json!(17)),
    ] {
        let mut library = original.clone();
        library["sites"][0]["versions"][1][field] = value;
        assert!(verify(&[output(LIBRARY.into(),library),bundle.clone()],deadline()).is_err(),"{field}");
    }
    let mut live = original.clone();
    live["sites"][0]["item"]["liveVersionId"] = json!(OTHER);
    assert!(verify(&[output(LIBRARY.into(),live),bundle.clone()],deadline()).is_err());
    let mut pending = original.clone();
    pending["sites"][0]["pending"] = json!({"type":"publish"});
    assert!(verify(&[output(LIBRARY.into(),pending),bundle.clone()],deadline()).is_err());
    let mut unknown = original;
    unknown["sites"][0]["item"]["status"] = json!("unknown");
    assert!(verify(&[output(LIBRARY.into(),unknown),bundle],deadline()).is_err());
}

#[test]
fn sites_graph_preserves_stale_selection_hint_but_rejects_duplicate_json_keys() {
    let mut library = library_fixture();
    // The original service normalizes a stale selection to no selection on
    // reopen; it is distinct from the verified generation/site graph.
    library["activeId"] = json!(OTHER);
    let bundle = bundle_fixture(SITE);
    assert_eq!(verify(&[output(LIBRARY.into(), library.clone()), bundle.clone()], deadline()).unwrap(),
        BTreeSet::from([SITE.to_owned()]));
    library["activeId"] = json!("malformed-id");
    assert!(verify(&[output(LIBRARY.into(), library), bundle.clone()], deadline()).is_err());

    let raw = r#"{"version":1,"vers\u0069on":1,"sites":[]}"#.to_owned().into_bytes();
    let duplicate = MigrationOutputFile { root:"data", destination:LIBRARY.into(), sha256:digest(&raw), bytes:raw };
    assert!(verify(&[duplicate], deadline()).is_err());
    let mut raw = String::from_utf8(bundle.bytes.clone()).unwrap();
    raw.pop();
    raw.push_str(r#", "historical":{"key":1,"key":1}}"#);
    let duplicate = MigrationOutputFile { root:"data", destination:bundle.destination, sha256:digest(raw.as_bytes()), bytes:raw.into_bytes() };
    assert!(verify(&[duplicate], deadline()).is_err());
    assert!(parse(br#"{"records":[{"siteId":"a","siteId":"a"}]}"#).is_err());
}

#[test]
fn sites_generation_baseline_requires_unique_content_addressed_object() {
    let bytes = b"saved baseline".to_vec();
    let key = digest(&bytes);
    let entry = MigrationOutputFile { root: "data", destination: format!("{}{key}", super::super::OBJECTS),
        sha256: key.clone(), bytes: bytes.clone() };
    assert!(super::super::baseline_object(std::slice::from_ref(&entry), &key, bytes.len() as u64));
    let mut forged = entry.clone();
    forged.bytes[0] ^= 1;
    assert!(!super::super::baseline_object(&[forged], &key, bytes.len() as u64));
    assert!(!super::super::baseline_object(&[entry.clone(), entry], &key, bytes.len() as u64));
    assert!(!super::super::baseline_object(&[], &key, bytes.len() as u64));
}
