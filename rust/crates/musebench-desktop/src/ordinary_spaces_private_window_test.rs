use super::*;
use musebench_platform::ordinary_profile::OrdinaryLocalSpaces;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(super) struct SharingProof {
    guest: Arc<OrdinaryProfile>,
    base: PathBuf,
    identity: Value,
}
fn call(owner: &mut OrdinaryLocalSpaces, input: Value) -> Value {
    owner.request(&input, Instant::now()+Duration::from_secs(8))
        .unwrap_or_else(|error| panic!("{}: {error:?}", input["operation"]))
}
impl SharingProof {
    pub(super) fn prepare(profile: Arc<OrdinaryProfile>, base: &Path, reopen: bool) -> Self {
        let path = base.join("disposable-spaces-guest");
        let intent = crate::ordinary_launch_intent(&["--ordinary-code".into(),
            if reopen {"--existing-native-data-dir"} else {"--new-native-data-dir"}.into(),
            path.to_string_lossy().into_owned()]).unwrap();
        let guest = Arc::new(if reopen {
            OrdinaryProfile::open_existing(intent.profile_request(), intent.scope())
        } else { OrdinaryProfile::create(intent.profile_request(), intent.scope()) }.unwrap());
        let marker = base.join("spaces-window-public.json");
        let identity = if reopen {
            serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap()
        } else {
            let mut host = OrdinaryLocalSpaces::open(profile).unwrap();
            let mut editor = OrdinaryLocalSpaces::open(guest.clone()).unwrap();
            let list = call(&mut host, json!({"operation":"list"}));
            let room = call(&mut host, json!({"operation":"create","serial":list["serial"],"name":"Window sharing","displayName":"Owner"}));
            let people = call(&mut host, json!({"operation":"reviewPeople","serial":room["serial"]}));
            let offer = call(&mut host, json!({"operation":"invite","serial":people["view"]["serial"],"role":"editor"}));
            let list = call(&mut editor, json!({"operation":"list"}));
            let review = call(&mut editor, json!({"operation":"reviewJoin","serial":list["serial"],"invitation":offer["invitation"]}));
            let joined = call(&mut editor, json!({"operation":"join","serial":list["serial"],"reviewId":review["join"]["reviewId"],"displayName":"Window guest"}));
            let public = json!({"membership":joined["activeId"],"member":joined["snapshot"]["self"]["id"],
                "space":room["snapshot"]["space"]["id"],"port":host.sharing_port().unwrap()});
            std::fs::write(marker,serde_json::to_vec(&public).unwrap()).unwrap();
            public
        };
        Self { guest, base: base.into(), identity }
    }
    pub(super) fn port(&self) -> u16 { self.identity["port"].as_u64().unwrap().try_into().unwrap() }
    pub(super) fn verify(self, reopen: bool) {
        let mut guest = OrdinaryLocalSpaces::open(self.guest).unwrap();
        let list = call(&mut guest,json!({"operation":"list"}));
        let deadline = Instant::now() + Duration::from_secs(10);
        let params = json!({"operation":"reviewGuest","serial":list["serial"],"id":self.identity["membership"]});
        // Wait for ordinary window startup without navigating to its Spaces panel.
        let reviewed = loop {
            if let Ok(view) = guest.request(&params,deadline) {break view;}
            assert!(Instant::now()<deadline, "The background listener never appeared");
            std::thread::sleep(Duration::from_millis(40));
        };
        let peer = reviewed["guest"]["peer"].as_str().unwrap();
        assert!(peer.ends_with(&format!("(process {})",std::process::id())));
        assert_eq!(reviewed["guest"]["spaceId"],self.identity["space"]);
        let view = call(&mut guest,json!({"operation":"openGuest","serial":list["serial"],"reviewId":reviewed["guest"]["reviewId"]}));
        assert_eq!(view["snapshot"]["self"]["id"], self.identity["member"]);
        let marker = self.base.join("spaces-window-page.json");
        let note = if reopen {
            let id:Value=serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();
            call(&mut guest,json!({"operation":"openPage","serial":view["serial"],"pageId":id}))
        } else {
            let note=call(&mut guest,json!({"operation":"savePage","serial":view["serial"],"title":"Retained note","body":"Shared while the owner used Code.","pageId":null,"expectedRevision":null}));
            std::fs::write(marker,serde_json::to_vec(&note["page"]["id"]).unwrap()).unwrap();
            note
        };
        assert_eq!(note["page"]["body"],"Shared while the owner used Code.");
        assert_eq!(note["page"]["revision"],1);
        println!("Confirmed normal window hosts its original Spaces port with the same guest and note; process={}, cold_reopen={reopen}",std::process::id());
    }
}
