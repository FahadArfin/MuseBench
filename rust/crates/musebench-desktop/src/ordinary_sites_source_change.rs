//! Structural edits operate on a reviewed file in a local bundle. A destination
//! is always a public site path inside the bundle, never a filesystem path.
use super::*;
use sha2::{Digest, Sha256};
#[path = "ordinary_sites_references.rs"]
mod references;
#[path = "ordinary_sites_asset_moves.rs"]
mod asset_moves;
#[path = "ordinary_sites_folder_moves.rs"]
mod folder_moves;
#[path = "ordinary_sites_static_gif.rs"]
mod static_gif;
#[cfg(test)]
#[path = "ordinary_sites_folder_move_test.rs"]
mod folder_move_test;
#[cfg(test)]
#[path = "ordinary_sites_inter_test.rs"]
mod inter_test;
#[path = "ordinary_sites_inter.rs"]
mod inter;

// Reject ambiguous public paths conservatively. Unicode lowercase alone
// misses cases such as dotless i and I on case-insensitive Windows volumes.
// Compare components so a textual prefix cannot be mistaken for a folder.
fn asset_path_conflicts(existing: &str, destination: &str) -> bool {
    fn same_component(a: &str, b: &str) -> bool {
        a == b || a.to_lowercase() == b.to_lowercase() || a.to_uppercase() == b.to_uppercase()
    }
    let mut a = existing.split('/');
    let mut b = destination.split('/');
    loop {
        match (a.next(), b.next()) {
            (Some(left), Some(right)) if left == right => {}
            (Some(left), Some(right)) if same_component(left, right) => return true,
            (Some(_), Some(_)) => return false,
            _ => return true,
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn imported_asset_rejects_unicode_and_ancestor_aliases() {
    assert!(asset_path_conflicts("images/\u{131}.png", "IMAGES/I.png"));
    assert!(asset_path_conflicts("images/Logo.png", "images/logo.PNG"));
    assert!(asset_path_conflicts("images", "images/logo.png"));
    assert!(asset_path_conflicts("images/logo.png", "IMAGES"));
    assert!(asset_path_conflicts("images/a.png", "IMAGES/b.png"));
    assert!(!asset_path_conflicts("images-old/logo.png", "images/logo.png"));
    assert!(!asset_path_conflicts("images/a.png", "images/ab.png"));
}

fn site_image_admitted(destination: &str, bytes: &[u8]) -> bool {
    if !sites_bundle::asset_path(destination) || bytes.is_empty() || bytes.len() > sites_bundle::FILE_LIMIT {
        return false;
    }
    sites_edit::mime(destination).is_some_and(|mime| match mime {
        "image/gif" => static_gif::admitted(bytes),
        _ => musebench_platform::image_media::decode_raster(bytes, mime).is_some(),
    })
}

#[cfg(test)]
#[test]
fn site_image_requires_matching_raster_and_safe_public_path() {
    let png = [137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,8,2,0,0,0,
        144,119,83,222,0,0,0,12,73,68,65,84,120,156,99,96,96,96,0,0,0,4,0,1,246,23,56,85,
        0,0,0,0,73,69,78,68,174,66,96,130];
    assert!(site_image_admitted("images/banner.png", &png));
    for path in ["../banner.png", "images/banner.jpg", "index.html", "fonts/x.woff"] {
        assert!(!site_image_admitted(path, &png));
    }
    assert!(!site_image_admitted("images/banner.png", &png[..30]));
    assert!(!site_image_admitted("images/banner.png", &vec![0; sites_bundle::FILE_LIMIT + 1]));
}

#[cfg(test)]
#[test]
fn site_image_save_reopens_and_rejects_collision_and_stale_review() {
    use super::tests::{fixture_directory, open_test_profile};
    use std::{path::Path, time::Duration};
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory = fixture_directory(&repo);
    let profile = open_test_profile(&directory, "--new-native-data-dir");
    let png = vec![137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,8,2,0,0,0,
        144,119,83,222,0,0,0,12,73,68,65,84,120,156,99,96,96,96,0,0,0,4,0,1,246,23,56,85,
        0,0,0,0,73,69,78,68,174,66,96,130];
    let deadline = Instant::now() + Duration::from_secs(45);
    let (id, next) = {
        let mut storage = OrdinaryLocalSites::open(profile.clone()).unwrap();
        let mut binding = SitesReadBinding::default();
        let mut actor = NativeSites { storage: &mut storage, sites_read: &mut binding };
        actor.try_request_sized(&json!({"operation":"list"}), deadline, true).unwrap().unwrap();
        let created = actor.try_request_sized(&json!({"operation":"create","revision":null,"title":"Image fixture","template":"blank"}), deadline, true).unwrap().unwrap();
        let id = created["item"]["id"].as_str().unwrap().to_owned();
        let old = created["item"]["draftHash"].as_str().unwrap().to_owned();
        let request = json!({"id":id,"revision":created["revision"],"draftHash":old,"file":"index.html","destination":"images/banner.png"});
        let before = actor.storage.sites_library().unwrap().unwrap();
        assert!(actor.import_image(&request, png.clone(), || false, deadline).is_err());
        assert_eq!(actor.storage.sites_library().unwrap().unwrap(), before);
        let saved = actor.import_image(&request, png.clone(), || true, deadline).unwrap();
        let next = saved["item"]["draftHash"].as_str().unwrap().to_owned();
        assert_ne!(next, old);
        let after = actor.storage.sites_library().unwrap().unwrap();
        assert!(matches!(actor.import_image(&request, png.clone(), || true, deadline), Err(HostError::Stale)));
        let page = actor.try_request_sized(&json!({"operation":"files","id":id,"revision":saved["revision"],"draftHash":next,"offset":0}), deadline, true).unwrap().unwrap();
        let details = json!({"operation":"assetDetails","id":id,"revision":saved["revision"],"draftHash":next,
            "file":"index.html","path":"images/banner.png","asset":{"pageId":page["pageId"],"bytes":png.len()}});
        let found = actor.asset_details(&details, deadline).unwrap();
        assert_eq!(found["format"], "png");
        assert_eq!(found["width"], 1);
        assert_eq!(found["height"], 1);
        assert_eq!(found["sha256"], format!("{:x}", Sha256::digest(&png)));
        let mut stale = details.clone();
        stale["asset"]["pageId"] = json!("stale");
        assert!(matches!(actor.asset_details(&stale, deadline), Err(HostError::Stale)));
        let mut malformed = details.clone();
        malformed["asset"]["bytes"] = json!("invalid");
        assert!(matches!(actor.asset_details(&malformed, deadline), Err(HostError::Stale)));
        let collision = json!({"id":id,"revision":saved["revision"],"draftHash":next,"file":"index.html","destination":"images/banner.png"});
        assert!(matches!(actor.import_image(&collision, png.clone(), || true, deadline), Err(HostError::Conflict)));
        assert_eq!(actor.storage.sites_library().unwrap().unwrap(), after);
        (id, next)
    };
    let reopened = OrdinaryLocalSites::open(profile).unwrap();
    let bundle = reopened.sites_bundle(&id, &next).unwrap().unwrap();
    let mut found = Vec::new();
    sites_bundle::scan_editor(&bundle, &next, None, |path, bytes, _| {
        if path == "images/banner.png" { found.push(bytes.to_vec()); }
        Some(())
    }).unwrap();
    assert_eq!(found, vec![png]);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn site_font_import_preserves_version_and_rejects_stale_collision() {
    use super::tests::{fixture_directory, open_test_profile};
    use std::{path::Path, time::Duration};
    let repo=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory=fixture_directory(&repo);
    let profile=open_test_profile(&directory,"--new-native-data-dir");
    let font=include_bytes!("work_artboard_fonts/inter-latin-wght-normal.woff2").to_vec();
    let deadline=Instant::now()+Duration::from_secs(45);
    let (id, current) = {
        let mut storage=OrdinaryLocalSites::open(profile.clone()).unwrap();
        let mut binding=SitesReadBinding::default();
        let mut actor=NativeSites {storage:&mut storage,sites_read:&mut binding};
        actor.try_request_sized(&json!({"operation":"list"}),deadline,true).unwrap().unwrap();
        let created=actor.try_request_sized(&json!({"operation":"create","revision":null,"title":"Font fixture","template":"blank"}),deadline,true).unwrap().unwrap();
        let id=created["item"]["id"].as_str().unwrap().to_owned();
        let old=created["item"]["draftHash"].as_str().unwrap().to_owned();
        let request=json!({"id":id,"revision":created["revision"],"draftHash":old,"file":"index.html","destination":"fonts/body.woff2"});
        let before=actor.storage.sites_library().unwrap().unwrap();
        assert!(actor.import_font(&request,"woff2",font.clone(),||false,deadline).is_err());
        assert!(actor.import_font(&request,"ttf",font.clone(),||true,deadline).is_err());
        assert_eq!(actor.storage.sites_library().unwrap().unwrap(),before);
        let saved=actor.import_font(&request,"woff2",font.clone(),||true,deadline).unwrap();
        assert!(actor.import_font(&request,"woff2",font.clone(),||true,deadline).is_err());
        let current=saved["item"]["draftHash"].as_str().unwrap().to_owned();
        let revision=saved["revision"].clone();
        let history=actor.try_request_sized(&json!({"operation":"versions","id":id,"revision":revision,"draftHash":current}),deadline,true).unwrap().unwrap();
        assert!(history["versions"].as_array().unwrap().iter().any(|v|v["hash"]==old));
        let after=actor.storage.sites_library().unwrap().unwrap();
        let duplicate=json!({"id":id,"revision":revision,"draftHash":current,"file":"index.html","destination":"FONTS/BODY.WOFF2"});
        assert!(matches!(actor.import_font(&duplicate,"woff2",font.clone(),||true,deadline),Err(HostError::Conflict)));
        assert_eq!(actor.storage.sites_library().unwrap().unwrap(),after);
        (id, current)
    };
    let reopened=OrdinaryLocalSites::open(profile).unwrap();
    let bundle=reopened.sites_bundle(&id,&current).unwrap().unwrap();
    let mut captured=None;
    sites_bundle::scan_editor(&bundle,&current,None,|path,bytes,_|{
        if path=="fonts/body.woff2" {captured=Some(bytes.to_vec());}Some(())
    }).unwrap();
    assert_eq!(captured,Some(font));
}

impl LocalSitesActor {
    pub(crate) fn asset_destination(source: &str, target: &str) -> bool {
        source != target && sites_bundle::asset_path(source) && sites_bundle::asset_path(target)
            && sites_edit::mime(source).is_some_and(|mime| Some(mime) == sites_edit::mime(target))
    }
}

impl<S: OrdinarySitesStorage> NativeSites<'_, S> {
    /// Read only the selected asset's metadata from a fully verified draft.
    pub(super) fn asset_details(&mut self, p: &Value, deadline: Instant) -> Result<Value, HostError> {
        if !exact(p, &["operation", "id", "revision", "draftHash", "file", "path", "asset"])
            || !exact(&p["asset"], &["pageId", "bytes"]) || p["operation"] != "assetDetails"
            || Instant::now() >= deadline || !self.storage.sites_available() { return Err(HostError::Rejected); }
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let editor = p["file"].as_str().ok_or(HostError::Rejected)?;
        let path = p["path"].as_str().filter(|path| sites_bundle::asset_path(path)).ok_or(HostError::Rejected)?;
        let request = json!({"operation":"versions","id":id,"revision":p["revision"],"draftHash":draft});
        let binding = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        let selected = &binding["selection"];
        if !self.sites_read.owns_local_writes() || !self.sites_read.admits(&request)
            || !self.sites_read.editing_file(id, editor) || !self.sites_read.listed_asset(&p["asset"], path)
            || binding["revision"] != p["revision"] || selected["id"] != id
            || selected["draftHash"] != draft || selected["file"] != editor { return Err(HostError::Stale); }
        let library = self.storage.sites_library().map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?;
        self.sites_read.project(&request, Some(&library)).ok_or(HostError::Stale)?;
        let bundle = self.storage.sites_bundle(id, draft).map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?;
        if selected["bundleRevision"] != format!("{:x}", Sha256::digest(&bundle)) { return Err(HostError::Stale); }
        let mut result = None;
        sites_bundle::scan_editor(&bundle, draft, None, |name, bytes, digest| {
            if Instant::now() >= deadline { return None; }
            if name == path {
                if p["asset"]["bytes"].as_u64() != Some(bytes.len() as u64) { return None; }
                let mime = sites_edit::mime(name)?;
                let dimensions = if matches!(mime, "image/png" | "image/jpeg" | "image/webp") {
                    let image = musebench_platform::image_media::decode_raster(bytes, mime)?;
                    Some((image.width(), image.height()))
                } else if mime == "image/gif" { static_gif::dimensions(bytes) } else { None };
                let format = match mime { "image/png" => Some("png"), "image/jpeg" => Some("jpeg"), "image/webp" => Some("webp"), "image/gif" if dimensions.is_some() => Some("gif"), _ => None };
                result = Some(json!({"id":id,"revision":p["revision"],"draftHash":draft,"file":editor,
                    "path":path,"pageId":p["asset"]["pageId"],"bytes":bytes.len(),"sha256":digest,
                    "format":format,"width":dimensions.map(|d|d.0),"height":dimensions.map(|d|d.1)}));
            }
            Some(())
        }).ok_or(HostError::Rejected)?;
        if Instant::now() >= deadline || !self.sites_read.matches_revision(self.storage.sites_library().map_err(|_|HostError::Rejected)?.as_deref()) { return Err(HostError::Stale); }
        result.ok_or(HostError::Stale)
    }

    pub(super) fn import_image(&mut self, p: &Value, bytes: Vec<u8>, current: impl Fn() -> bool, deadline: Instant) -> Result<Value, HostError> {
        self.import_asset(p,None,bytes,current,deadline)
    }

    pub(super) fn import_font(&mut self, p:&Value, source_extension:&str, bytes:Vec<u8>, current:impl Fn()->bool, deadline:Instant)->Result<Value,HostError> {
        self.import_asset(p,Some(source_extension),bytes,current,deadline)
    }

    fn import_asset(&mut self, p:&Value, font_extension:Option<&str>, bytes:Vec<u8>, current:impl Fn()->bool, deadline:Instant)->Result<Value,HostError> {
        if !exact(p, &["id", "revision", "draftHash", "file", "destination"])
            || !self.sites_read.owns_local_writes() || !self.storage.sites_available()
            || !self.storage.sites_cold_selection_available().map_err(|_| HostError::Rejected)?
            || Instant::now() >= deadline || !current() { return Err(HostError::Rejected); }
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let editor = p["file"].as_str().ok_or(HostError::Rejected)?;
        let destination = p["destination"].as_str().ok_or(HostError::Rejected)?;
        let accepted=if let Some(source)=font_extension {
            destination.rsplit_once('.').is_some_and(|(_,ext)|ext.eq_ignore_ascii_case(source))
                && LocalSitesActor::font_admitted(destination,&bytes)
        } else {site_image_admitted(destination,&bytes)};
        if !sites_bundle::editable_path(editor) || !accepted {
            return Err(HostError::Rejected);
        }
        let request = json!({"operation":"versions","id":id,"revision":p["revision"],"draftHash":draft});
        let binding = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        let selected = &binding["selection"];
        if !self.sites_read.admits(&request) || !self.sites_read.editing_file(id, editor)
            || binding["revision"] != p["revision"] || selected["id"] != id
            || selected["draftHash"] != draft || selected["file"] != editor { return Err(HostError::Stale); }
        let library = self.storage.sites_library().map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        let history = self.sites_read.project(&request, Some(&library)).ok_or(HostError::Stale)?;
        let versions = history["versions"].as_array().ok_or(HostError::Stale)?;
        let raw_bundle = self.storage.sites_bundle(id, draft).map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        let raw = Sha256::digest(&raw_bundle);
        if selected["bundleRevision"] != format!("{raw:x}") { return Err(HostError::Stale); }
        let mut files = Vec::new();
        let original = sites_bundle::scan_editor(&raw_bundle, draft, None, |path, data, _| {
            if Instant::now() >= deadline { return None; }
            files.push((path.to_owned(), data.to_vec())); Some(())
        }).ok_or(HostError::Stale)?;
        if !original.editable.iter().any(|(path, _)| path == editor) { return Err(HostError::Stale); }
        if files.iter().any(|(path, _)| asset_path_conflicts(path, destination)) {
            return Err(HostError::Conflict);
        }
        files.push((destination.to_owned(), bytes));
        if !current() || Instant::now() >= deadline { return Err(HostError::Stale); }
        self.save_changed_files_guarded(p, &library, versions, raw.into(), original, files, editor,
            font_extension.map(|_| "Before importing a font"), deadline, current)
    }

    pub(super) fn change_source(&mut self, p: &Value, deadline: Instant) -> Result<Value, HostError> {
        let reviewing = p["operation"] == "sourceReferences";
        let action = p["action"].as_str().ok_or(HostError::Rejected)?;
        let folder = action == "moveAssets";
        let whole_folder = action == "moveFolder";
        let drops_path = matches!(action, "rename" | "remove") || folder || whole_folder;
        let asset = p.get("asset");
        let mut keys = vec!["operation", "id", "revision", "draftHash", "file", "action", "destination"];
        if let Some(info) = asset {
            if whole_folder || !(drops_path || action == "copy") || !exact(info, &["editor", "pageId", "bytes"]) {
                return Err(HostError::Rejected);
            }
            keys.push("asset");
        }
        // Moving or deleting a binary asset always requires the exact review,
        // even if the user chose to leave every source file unchanged.
        let reviewed = !reviewing && (whole_folder || asset.is_some() && drops_path
            || action == "rename" && p.get("digest").is_some());
        if reviewed {
            keys.extend(["digest", "selected"]);
        } else if action == "page" {
            keys.extend(["pageTitle", "pageText", "hasStyles"]);
        }
        if !exact(p, &keys)
            || !self.sites_read.owns_local_writes()
            || !self.storage.sites_available()
            || Instant::now() >= deadline
            || !self.storage.sites_cold_selection_available().map_err(|_|HostError::Rejected)?
        {
            return Err(HostError::Rejected);
        }
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let file = p["file"].as_str().ok_or(HostError::Rejected)?;
        let destination = p["destination"].as_str().ok_or(HostError::Rejected)?;
        let editor = match asset {
            Some(info) => info["editor"].as_str().ok_or(HostError::Rejected)?,
            None => file,
        };
        let supported = match p["operation"].as_str() {
            Some("sourceReferences") => matches!(action, "search" | "rename" | "remove" | "moveAssets" | "moveFolder"),
            Some("changeSource") => matches!(action, "add" | "inter" | "page" | "copy" | "rename" | "remove" | "moveAssets" | "moveFolder"),
            _ => false,
        };
        if !supported
            || !sites_bundle::editable_path(editor)
            || asset.is_some() && !sites_bundle::asset_path(file)
            || drops_path && file == "index.html"
            || if action == "search" {
                destination.trim().is_empty() || destination.encode_utf16().count() > 512
                    || destination.chars().any(char::is_control)
            } else if action == "inter" {
                destination != LocalSitesActor::INTER_PATH
            } else if action == "remove" {
                !destination.is_empty()
            } else if folder {
                asset.is_none() || LocalSitesActor::asset_folder_target(file, destination, file).is_none()
            } else if whole_folder {
                asset.is_some() || LocalSitesActor::source_folder_target(file,destination,file).is_none()
            } else if asset.is_some() {
                !LocalSitesActor::asset_destination(file, destination)
            } else {
                destination == file
                    || !sites_bundle::editable_path(destination)
                    || !matches!(action, "add" | "page") && sites_edit::mime(file) != sites_edit::mime(destination)
            }
        {
            return Err(HostError::Rejected);
        }

        let request = json!({"operation":"versions","id":id,"revision":p["revision"],"draftHash":draft});
        let binding = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        let selected = &binding["selection"];
        if !self.sites_read.admits(&request) || !self.sites_read.editing_file(id, editor)
            || asset.is_some_and(|info| !self.sites_read.listed_asset(info, file))
            || binding["revision"] != p["revision"] || selected["id"] != id
            || selected["draftHash"] != draft || selected["file"] != editor
        {
            return Err(HostError::Stale);
        }
        let library = self.storage.sites_library().map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?;
        let history = self.sites_read.project(&request, Some(&library)).ok_or(HostError::Stale)?;
        let versions = history["versions"].as_array().ok_or(HostError::Stale)?;
        let current = self.storage.sites_bundle(id,draft).map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?;
        let raw = Sha256::digest(&current);
        if selected["bundleRevision"] != format!("{raw:x}") {
            return Err(HostError::Stale);
        }

        // Keep every byte, including a UTF-8 BOM, except for selected link
        // spans. The final reader rechecks collisions and all size limits.
        let mut files = Vec::new();
        let original = sites_bundle::scan_editor(&current, draft, None, |path,data,_| {
            if Instant::now() >= deadline { return None; }
            files.push((path.to_owned(),data.to_vec()));
            Some(())
        }).ok_or(HostError::Stale)?;
        if !original.editable.iter().any(|(name,_)| name == editor)
            || asset.is_some_and(|info| !files.iter().any(|(path, bytes)| {
                path == file && info["bytes"].as_u64() == Some(bytes.len() as u64)
            }))
        {
            return Err(HostError::Stale);
        }
        let moves = if folder {
            let info = asset.ok_or(HostError::Rejected)?;
            Some(asset_moves::Plan::new(&files, file, destination, |path, bytes| {
                self.sites_read.listed_asset(&json!({"pageId":info["pageId"],"bytes":bytes}), path)
            })?)
        } else { None };
        let full_moves=if whole_folder {Some(folder_moves::Plan::new(&files,file,destination)?)}else{None};
        let move_review = if let Some(plan)=&moves {
            Some(references::MovePlan {targets:&plan.targets,rows:json!(&plan.rows),folder:false})
        } else {full_moves.as_ref().map(|plan|references::MovePlan {
            targets:&plan.targets,rows:json!(&plan.rows),folder:true,
        })};
        if reviewing || reviewed {
            let report = references::review(&mut files,p,file,destination,action,move_review.as_ref(),deadline)?;
            if reviewing { return Ok(report); }
        }
        if Instant::now() >= deadline { return Err(HostError::Rejected); }
        let index = files.iter().position(|(path,_)| path == file).ok_or(HostError::Stale)?;
        match action {
            "inter" => inter::append(&mut files)?,
            "add" => files.push((destination.to_owned(),Vec::new())),
            "page" => {
                let has_styles = original.editable.iter().any(|(path, _)| path == "styles.css");
                if p["hasStyles"] != has_styles { return Err(HostError::Stale); }
                let source = LocalSitesActor::page_source(
                    destination,
                    p["pageTitle"].as_str().ok_or(HostError::Rejected)?,
                    p["pageText"].as_str().ok_or(HostError::Rejected)?,
                    has_styles,
                ).ok_or(HostError::Rejected)?;
                files.push((destination.to_owned(), source.into_bytes()));
            }
            "copy" => files.push((destination.to_owned(),files[index].1.clone())),
            "moveAssets" => moves.ok_or(HostError::Rejected)?.apply(&mut files)?,
            "moveFolder" => full_moves.ok_or(HostError::Rejected)?.apply(&mut files)?,
            "rename" => files[index].0 = destination.to_owned(),
            "remove" => { files.remove(index); }
            _ => return Err(HostError::Rejected),
        }
        let moved_editor=if whole_folder {Some(LocalSitesActor::source_folder_target(file,destination,file).ok_or(HostError::Rejected)?)}else{None};
        let open = if asset.is_some() { editor } else if action == "remove" { "index.html" }
            else if let Some(path)=moved_editor.as_deref(){path}else{destination};
        let label = match action {
            "inter" => Some("Before adding Inter fonts"),
            "moveAssets" => Some("Before moving folder assets"),
            "moveFolder" => Some("Before moving source folder"),
            "remove" if asset.is_some() => Some("Before removing an asset"),
            "rename" if asset.is_some() => Some("Before renaming an asset"),
            "remove" => Some("Before removing a source file"),
            "rename" => Some("Before renaming a source file"),
            _ => None,
        };
        self.save_changed_files(p,&library,versions,raw.into(),original,files,open,label,deadline)
    }

    // Construct the checkpoint in memory; the checked draft replacement
    // commits this library and the new draft pointer in the same publication.
    fn checkpoint_before_edit(
        library: &[u8], versions: &[Value], id: &str, draft: &str,
        original: &sites_bundle::DraftBundle, label: &str, now: &str,
    ) -> Result<Option<Vec<u8>>, HostError> {
        if versions.iter().any(|row| row["hash"] == draft) {
            return Ok(None);
        }
        if versions.len() >= 30 {
            return Err(HostError::Conflict);
        }
        let version_id = sites_edit::native_id().ok_or(HostError::Rejected)?;
        let input = json!({"id":id,"draftHash":draft,"label":label,
            "expectedLatest":versions.first().map(|row| &row["id"])});
        Ok(Some(sites_edit::add_version(
            library, &input, &version_id, now, original.count, original.total,
        ).ok_or(HostError::Rejected)?.0))
    }

    /// Validate the selected preimage and reserve history capacity in memory.
    /// This does not publish a version or change the actor's reviewed revision.
    pub(super) fn replacement_checkpoint(
        &self, library: &[u8], id: &str, draft: &str, original: &[u8],
        label: &str, now: &str,
    ) -> Result<Option<Vec<u8>>, HostError> {
        let request = json!({"operation":"versions","id":id,
            "revision":format!("{:x}", Sha256::digest(library)), "draftHash":draft});
        if !self.sites_read.admits(&request) {
            return Err(HostError::Stale);
        }
        let history = self.sites_read.project(&request, Some(library)).ok_or(HostError::Stale)?;
        let versions = history["versions"].as_array().ok_or(HostError::Stale)?;
        let original = sites_bundle::read_editor_draft(original, draft, None, true)
            .ok_or(HostError::Stale)?;
        Self::checkpoint_before_edit(library, versions, id, draft, &original, label, now)
    }

    /// Both file management and selective recovery keep the same library
    /// and bundle identities through the final checked storage replacement.
    pub(super) fn save_changed_files(
        &mut self, p: &Value, library: &[u8], versions: &[Value], raw: [u8;32],
        original: sites_bundle::DraftBundle, files: Vec<(String,Vec<u8>)>, open: &str,
        checkpoint: Option<&str>, deadline: Instant,
    ) -> Result<Value,HostError> {
        self.save_changed_files_guarded(p, library, versions, raw, original, files, open, checkpoint, deadline, || true)
    }

    fn save_changed_files_guarded(
        &mut self, p: &Value, library: &[u8], versions: &[Value], raw: [u8;32],
        original: sites_bundle::DraftBundle, files: Vec<(String,Vec<u8>)>, open: &str,
        checkpoint: Option<&str>, deadline: Instant, current: impl Fn() -> bool,
    ) -> Result<Value,HostError> {
        if Instant::now() >= deadline { return Err(HostError::Rejected); }
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let (mut bundle, text, sha1) = sites_edit::source_bundle(files,open).ok_or(HostError::Rejected)?;
        if bundle.hash == draft { return Err(HostError::Rejected); }
        if matches!(p["operation"].as_str(), Some("restoreFile" | "restoreFiles"))
            && p["resultHash"] != bundle.hash {
            return Err(HostError::Stale);
        }
        self.reuse_local_bundle(id, &mut bundle)?;
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        // The recovery entry and draft pointer are committed together. A full
        // history must never evict a version to make room for an automatic copy.
        let saved = match checkpoint {
            Some(label) => Self::checkpoint_before_edit(library, versions, id, draft, &original, label, &now)?,
            None => None,
        };
        let (next,item) = sites_edit::edit_library(saved.as_deref().unwrap_or(library),id,draft,&bundle.hash,&now)
            .ok_or(HostError::Rejected)?;
        if Instant::now() >= deadline || !current() { return Err(HostError::Rejected); }
        let stored = self.storage.sites_save_edit(id,draft,raw,Sha256::digest(library).into(),
            &bundle.hash,&bundle.bytes,&next).map_err(|e|self.sites_write_error(e))?;
        let receipt = json!({"revision":format!("{:x}",Sha256::digest(&next)), "item":item, "file":open,
            "fileSha1":sha1, "text":text,"hasStyles":bundle.has_styles});
        let pinned = stored.iter().map(|b|format!("{b:02x}")).collect::<String>();
        self.sites_read.selected_natively(&json!({"operation":"open"}), &receipt,&pinned);
        Ok(sites_library::with_local_slug(receipt,&next))
    }
}
