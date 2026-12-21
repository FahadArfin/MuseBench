use super::*;
use serde_json::json;

#[test]
fn hosting_offline_rejects_foreign_deploy_and_private_files() {
    let secret = "synthetic-secret";
    let foreign = json!({"id":"d1","site_id":"other","state":"ready"});
    assert!(read::parse_deploy(&foreign, secret, "s1").is_err());
    let site = read::parse_site(
        &json!({"id":"s1","name":secret,"ssl_url":"https://user@host.example"}),
        secret,
    )
    .unwrap();
    assert_ne!(site.name, secret);
    assert!(site.url.is_none());
    let mut files = Files::from([("index.html".into(), b"<p>Test</p>".to_vec())]);
    assert!(publish::validate(&files).is_ok());
    for path in [".env", "../index.html", "INDEX.HTML", "dir/.git/config.txt"] {
        files.insert(path.into(), vec![65]);
        assert!(publish::validate(&files).is_err());
        files.remove(path);
    }
    assert_ne!(
        hash_fields([&b"ab"[..], &b"c"[..]]),
        hash_fields([&b"a"[..], &b"bc"[..]])
    );
}

#[test]
fn historical_hosting_bundle_matches_native_canonical_version_hash() {
    let files=Files::from([("index.html".into(),b"<h1>Fixture</h1>".to_vec())]);
    assert_eq!(canonical_bundle_hash(&files).unwrap(),"6475095e3b89394391a94eacefae66ef7e9eab06b7068645c07c6c16e586f485");
    let different=Files::from([("index.html".into(),b"<h1>Different</h1>".to_vec())]);
    assert_ne!(canonical_bundle_hash(&files).unwrap(),canonical_bundle_hash(&different).unwrap());
}
