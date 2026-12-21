//! Disposable native actor/storage coverage for the reviewed subtree transaction.
use super::*;
use super::super::tests::{fixture_directory,open_test_profile};
use crate::platform_runtime::choose_site_directory;
use std::{fs,path::Path,time::Duration};

#[::core::prelude::v1::test]
fn native_sites_folder_move_review_apply_reopen_and_history() {
    let repo=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory=fixture_directory(&repo);
    let input=directory.with_extension("folder-move-input");
    fs::create_dir_all(input.join("pages/css")).unwrap();
    fs::write(input.join("index.html"),"<a href='pages/css/main.css?x#y'>CSS</a>").unwrap();
    fs::write(input.join("pages/home.html"),"<title>Home</title>").unwrap();
    fs::write(input.join("pages/css/main.css"),"a{background:url(../../global.css)}").unwrap();
    fs::write(input.join("global.css"),"/* kept */").unwrap();
    let profile=open_test_profile(&directory,"--new-native-data-dir");
    let mut actor=LocalSitesActor::new(profile);
    let wait=|ticket:SitesTicket|ticket.0.recv_timeout(Duration::from_secs(45)).unwrap();
    let request=|actor:&LocalSitesActor,value:Value|wait(actor.request(value).unwrap());
    let list=request(&actor,json!({"operation":"list"})).unwrap();
    let (folder,grant,_picker)=choose_site_directory(input);
    let imported=wait(actor.import_folder(list["revision"].as_str().map(str::to_owned),None,folder,grant).unwrap()).unwrap();
    let id=imported["item"]["id"].as_str().unwrap().to_owned();
    let old=imported["item"]["draftHash"].as_str().unwrap().to_owned();
    let revision=imported["revision"].as_str().unwrap().to_owned();
    let page=request(&actor,json!({"operation":"files","id":id,"draftHash":old,"revision":revision,"offset":0})).unwrap();
    let selected=request(&actor,json!({"operation":"openFile","id":id,"draftHash":old,"revision":revision,
        "file":"pages/home.html","pageId":page["pageId"]})).unwrap();
    assert_eq!(selected["text"],"<title>Home</title>");
    let review=json!({"operation":"sourceReferences","action":"moveFolder","id":id,
        "draftHash":old,"revision":revision,"file":"pages/home.html","destination":"docs/site"});
    let plan=request(&actor,review.clone()).unwrap();
    assert_eq!(plan["moves"].as_array().unwrap().len(),2);
    let rows=plan["files"].as_array().unwrap();
    let chosen=rows.iter().enumerate().filter_map(|(index,row)|
        row["changes"].as_array().is_some_and(|changes|!changes.is_empty()).then_some(index)).collect::<Vec<_>>();
    assert_eq!(chosen.len(),2);
    let before=fs::read(directory.join("source-data/sites/library.json")).unwrap();
    let mut stale=review.clone();stale["operation"]=json!("changeSource");stale["digest"]=json!("wrong");stale["selected"]=json!(&chosen);
    assert!(request(&actor,stale).is_err());
    let mut collision=review.clone();collision["destination"]=json!("global.css");
    assert!(request(&actor,collision).is_err());
    assert_eq!(fs::read(directory.join("source-data/sites/library.json")).unwrap(),before);
    let mut change=review;change["operation"]=json!("changeSource");change["digest"]=plan["digest"].clone();change["selected"]=json!(&chosen);
    let moved=request(&actor,change.clone()).unwrap();
    assert_eq!(moved["file"],"docs/site/home.html");
    assert_eq!(moved["text"],"<title>Home</title>");
    assert!(request(&actor,change).is_err());
    let current=moved["item"]["draftHash"].as_str().unwrap().to_owned();
    assert_ne!(current,old);
    actor.release();drop(actor);

    let reopened_profile=open_test_profile(&directory,"--existing-native-data-dir");
    let mut reopened=LocalSitesActor::new(reopened_profile.clone());
    let list=request(&reopened,json!({"operation":"list"})).unwrap();
    let selected=request(&reopened,json!({"operation":"open","id":id,"revision":list["revision"],"draftHash":current})).unwrap();
    assert_eq!(selected["text"],"<a href='docs/site/css/main.css?x#y'>CSS</a>");
    let page=request(&reopened,json!({"operation":"files","id":id,"revision":list["revision"],"draftHash":current,"offset":0})).unwrap();
    assert!(page["files"].as_array().unwrap().iter().any(|row|row["path"]=="docs/site/css/main.css"));
    assert!(!page["files"].as_array().unwrap().iter().any(|row|row["path"]=="pages/css/main.css"));
    let css=request(&reopened,json!({"operation":"openFile","id":id,"revision":list["revision"],"draftHash":current,
        "file":"docs/site/css/main.css","pageId":page["pageId"]})).unwrap();
    assert_eq!(css["text"],"a{background:url(../../../global.css)}");
    let history=request(&reopened,json!({"operation":"versions","id":id,"revision":list["revision"],"draftHash":current})).unwrap();
    let version=&history["versions"][0];
    assert_eq!(version["hash"],old);
    assert_eq!(version["label"],"Before moving source folder");
    let old_file=request(&reopened,json!({"operation":"versionRead","id":id,"revision":list["revision"],"draftHash":current,
        "versionId":version["id"],"versionHash":old,"file":"index.html"})).unwrap();
    assert_eq!(old_file["text"],"<a href='pages/css/main.css?x#y'>CSS</a>");
    reopened.release();drop(reopened);
    let storage=OrdinaryLocalSites::open(reopened_profile).unwrap();
    let bundle=storage.sites_bundle(&id,&old).unwrap().unwrap();
    let mut old_css=None;
    sites_bundle::scan_editor(&bundle,&old,None,|path,bytes,_| {
        if path=="pages/css/main.css" {old_css=Some(bytes.to_vec());}
        Some(())
    }).unwrap();
    assert_eq!(old_css.as_deref(),Some(&b"a{background:url(../../global.css)}"[..]));
}
