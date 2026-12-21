#[test]
fn worker_free_spaces_edits_original_hub_and_reopens_original_membership() {
    use crate::ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim};
    use crate::ordinary_profile::{OrdinaryLocalSpaces, SpacesRequestError};
    use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| repo.join("artifacts"))
        .canonicalize()
        .unwrap();
    let mut entropy = [0; 16];
    getrandom::fill(&mut entropy).unwrap();
    let base = base.to_str().unwrap();
    let path = Path::new(base.strip_prefix(r"\\?\").unwrap_or(base))
        .join(format!("spaces-cold-{:032x}", u128::from_le_bytes(entropy)));
    let open_at = |path: &Path, new: bool| {
        let intent = OrdinaryLaunchIntent::parse(
            &[
                "--ordinary-code".into(),
                if new {
                    "--new-native-data-dir"
                } else {
                    "--existing-native-data-dir"
                }
                .into(),
                path.to_str().unwrap().into(),
            ],
            UnverifiedOwnerClaim {
                generation: Some("spaces-test"),
                capability: Some(&"1".repeat(64)),
            },
        )
        .unwrap();
        Arc::new(
            if new {
                OrdinaryProfile::create(intent.profile_request(), intent.scope())
            } else {
                OrdinaryProfile::open_existing(intent.profile_request(), intent.scope())
            }
            .unwrap(),
        )
    };
    let open = |new|open_at(&path,new);
    let profile = open(true);
    let directory = path.join("source-data/spaces");
    let mut empty = OrdinaryLocalSpaces::open(profile.clone()).unwrap();
    assert_eq!(
        empty
            .request(
                &json!({"operation":"list"}),
                Instant::now() + Duration::from_secs(5)
            )
            .unwrap()["spaces"],
        json!([])
    );
    assert!(!directory.exists());
    drop(empty);
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let original = |directory: &Path, mode: &str, mut owner: ordinary_spaces_owner::OrdinarySpacesOwner| {
        owner.prepare_database().unwrap();
        let mut process = Command::new("node")
            .current_dir(&repo)
            .arg("test/fixtures/native-spaces-cold-workspace.mjs")
            .arg(directory)
            .arg(mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        let pipe = process.stdout.take().unwrap();
        let decode_hash = |v: &Value| -> Option<[u8; 32]> {
            let s = v.as_str()?;
            if s.len() != 64 {
                return None;
            }
            let mut bytes = [0; 32];
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
            }
            Some(bytes)
        };
        let mut receipt = None;
        for line in BufReader::new(pipe).lines() {
            let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let p = &msg["params"];
            let reply = match msg["method"].as_str().unwrap() {
                "available" => {
                    json!({"available":SecretProtector::windows().available(SecretPurpose::Spaces)})
                }
                "sealKey" => {
                    let bytes = zeroize::Zeroizing::new(
                        STANDARD.decode(p["key"].as_str().unwrap()).unwrap(),
                    );
                    assert_eq!(bytes.len(), 32);
                    let sealed = SecretProtector::windows()
                        .protect(SecretPurpose::Spaces, &bytes)
                        .unwrap();
                    json!({"sealed":STANDARD.encode(sealed.envelope())})
                }
                "openKey" => {
                    let sealed = ProtectedBytes::from_envelope(
                        STANDARD.decode(p["sealed"].as_str().unwrap()).unwrap(),
                    );
                    let key = SecretProtector::windows()
                        .unprotect(SecretPurpose::Spaces, &sealed)
                        .unwrap();
                    json!({"key":STANDARD.encode(key.expose())})
                }
                "validate" => {
                    owner.revalidate().unwrap();
                    Value::Null
                }
                "publish" => {
                    owner
                        .publish(
                            p["phase"].as_str().unwrap(),
                            p["tempLeaf"].as_str().unwrap(),
                            p["destinationLeaf"].as_str().unwrap(),
                            p["bytes"].as_u64().unwrap(),
                            decode_hash(&p["expectedSha256"]),
                            decode_hash(&p["sha256"]).unwrap(),
                        )
                        .unwrap();
                    Value::Null
                }
                "result" => {
                    receipt = Some(p.clone());
                    Value::Null
                }
                _ => panic!("Unexpected original fixture request"),
            };
            writeln!(input, "{reply}").unwrap();
            input.flush().unwrap();
        }
        assert!(process.wait().unwrap().success());
        receipt.unwrap()
    };
    let seed = original(
        &directory, "seed",
        ordinary_spaces_owner::OrdinarySpacesOwner::open(roots.clone()).unwrap(),
    );
    drop(roots);
    let mut spaces = OrdinaryLocalSpaces::open(open(false)).unwrap();
    let mut request =
        |params: Value| spaces.request(&params, Instant::now() + Duration::from_secs(10));
    let list = request(json!({"operation":"list"})).unwrap();
    assert_eq!(list["activeId"], seed["space"]);
    let mut state = request(json!({"operation":"refresh","serial":0})).unwrap();
    let page = &seed["page"];
    state =
        request(json!({"operation":"openPage","serial":state["serial"],"pageId":page})).unwrap();
    assert_eq!(state["page"]["body"], "Original body");
    let edit = json!({"operation":"savePage","serial":state["serial"],"pageId":page,"expectedRevision":1,"title":"Changed note","body":"Unicode \u{1f319}"});
    state = request(edit.clone()).unwrap();
    assert!(matches!(request(edit), Err(SpacesRequestError::Rejected)));
    state=request(json!({"operation":"restorePage","serial":state["serial"],"pageId":page,"expectedRevision":2,"revision":1})).unwrap();
    state=request(json!({"operation":"comment","serial":state["serial"],"pageId":page,"text":"Reviewed locally"})).unwrap();
    state=request(json!({"operation":"resolveComment","serial":state["serial"],"pageId":page,"commentId":state["discussion"]["items"][0]["id"],"resolved":true})).unwrap();
    state=request(json!({"operation":"savePage","serial":state["serial"],"pageId":null,"expectedRevision":null,"title":"Native note","body":"Native body"})).unwrap();
    assert!(request(json!({"operation":"create","serial":state["serial"],"name":"","displayName":"Owner"})).is_err());
    drop(spaces);
    let roots = OrdinarySourceRoots::prepare(open(false)).unwrap();
    let receipt = original(
        &directory, "readback",
        ordinary_spaces_owner::OrdinarySpacesOwner::open(roots.clone()).unwrap(),
    );
    assert_eq!(
        receipt,
        json!({"original":page,"created":state["page"]["id"],"space":seed["space"]})
    );
    drop(roots);
    let mut local = OrdinaryLocalSpaces::open(open(false)).unwrap();
    let mut call = |p: Value| local.request(&p, Instant::now() + Duration::from_secs(10));
    let catalog = call(json!({"operation":"list"})).unwrap();
    assert_eq!(catalog["spaces"].as_array().unwrap().len(), 2);
    let select = |serial: &Value,id: &Value| json!({"operation":"select","serial":serial,"id":id});
    let second = call(select(&catalog["serial"], &seed["alternate"])).unwrap();
    assert_eq!(second["snapshot"]["pages"][0]["id"], seed["alternatePage"]);
    assert!(matches!(call(select(&catalog["serial"], &seed["space"])), Err(SpacesRequestError::Rejected)));
    let opened = call(json!({"operation":"openPage","serial":second["serial"],"pageId":seed["alternatePage"]})).unwrap();
    let primary = call(select(&opened["serial"], &seed["space"])).unwrap();
    assert_eq!(primary["activeId"],seed["space"]);
    assert!(primary["page"].is_null());
    assert_eq!(primary["snapshot"]["pages"].as_array().unwrap().len(),2);
    let switched = call(select(&primary["serial"], &seed["alternate"])).unwrap();
    assert_eq!(switched["activeId"],seed["alternate"]);
    drop(local);
    let roots = OrdinarySourceRoots::prepare(open(false)).unwrap();
    let verified = original(&directory, "readback-switch", ordinary_spaces_owner::OrdinarySpacesOwner::open(roots).unwrap());
    assert_eq!(verified, json!({"primary":seed["space"],"alternate":seed["alternate"],"alternatePage":seed["alternatePage"]}));

    let create_path=path.with_file_name(format!("spaces-provision-{:032x}",u128::from_le_bytes(entropy)));
    let data=create_path.join("source-data/spaces");
    let mut native=OrdinaryLocalSpaces::open(open_at(&create_path,true)).unwrap();
    let ask=|owner:&mut OrdinaryLocalSpaces,req:Value|owner.request(&req,Instant::now()+Duration::from_secs(10));
    let empty=ask(&mut native,json!({"operation":"list"})).unwrap();
    assert_eq!(empty["spaces"],json!([]));assert!(!data.exists());
    let first=ask(&mut native,json!({"operation":"create","serial":0,"name":"First native space","displayName":"First member"})).unwrap();
    let page=ask(&mut native,json!({"operation":"savePage","serial":first["serial"],"pageId":null,"expectedRevision":null,"title":"Native provision note","body":"Retained across recovery"})).unwrap();
    let config:Value=serde_json::from_slice(&fs::read(data.join("hub.json")).unwrap()).unwrap();
    let addr=std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST,config["port"].as_u64().unwrap() as u16);
    assert!(std::net::TcpListener::bind(addr).is_err());
    let previous=fs::read(data.join("connections.bin")).unwrap();
    native.interrupt_next_creation_after_commit();
    let create=json!({"operation":"create","serial":page["serial"],"name":"Recovered native space","displayName":"Recovered member"});
    assert!(matches!(ask(&mut native,create.clone()),Err(SpacesRequestError::UnknownOutcome)));
    assert!(matches!(ask(&mut native,create),Err(SpacesRequestError::UnknownOutcome)));
    assert_eq!(fs::read(data.join("connections.bin")).unwrap(),previous);
    assert!(data.join(".ordinary-space-create-pending.bin").is_file());
    drop(native);
    drop(std::net::TcpListener::bind(addr).expect("release reserved loopback port on close"));
    let mut reopened=OrdinaryLocalSpaces::open(open_at(&create_path,false)).unwrap();
    let list=ask(&mut reopened,json!({"operation":"list"})).unwrap();
    assert_eq!(list["spaces"].as_array().unwrap().len(),2);
    assert!(!data.join(".ordinary-space-create-pending.bin").exists());
    assert_ne!(list["activeId"],first["activeId"]);
    drop(reopened);
    let roots=OrdinarySourceRoots::prepare(open_at(&create_path,false)).unwrap();
    let confirmed=original(&data,"readback-provision",ordinary_spaces_owner::OrdinarySpacesOwner::open(roots).unwrap());
    assert_eq!(confirmed,json!({"first":first["activeId"],"second":list["activeId"],"page":page["page"]["id"]}));
}
