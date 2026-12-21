use super::{exact, hash, sites_bundle, sites_library};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct FilePage {
    id: String,
    files: Vec<String>,
    assets: Vec<(String, u64)>,
}

/// Binds native reads and the first dependent source action to the same saved
/// data. Selecting a site in memory leaves the persisted activeId unchanged.
#[derive(Clone, Default)]
pub(crate) struct SitesReadBinding {
    revision: Option<Option<String>>,
    selected: Option<(String, String)>,
    selected_file: Option<String>,
    source_seen: bool,
    pending_review: Option<Value>,
    page: Option<FilePage>,
    bundle_revision: Option<String>,
    native_opened: bool,
    retirement_review: Option<String>,
}

impl SitesReadBinding {

    pub(super) fn owns_local_writes(&self)->bool{!self.source_seen && self.revision.is_some()}
    pub(super) fn version_review(&self, params:&Value)->Option<&str> {
        if !self.owns_local_writes() || !self.matches_selection_revision(params) ||
            !exact(params,&["operation","revision","id","draftHash","label","expectedLatest"]) {return None;}
        let (id,hash)=self.selected.as_ref()?;
        if params["id"].as_str()!=Some(id)||params["draftHash"].as_str()!=Some(hash){return None;}
        self.bundle_revision.as_deref()
    }
    pub(super) fn version_saved(&mut self, params:&Value, result:&Value){
        self.observe(params,result);
        if let Some(review)=self.pending_review.as_mut(){review["revision"]=result["revision"].clone();}
    }

    pub(super) fn set_retirement_review(&mut self, digest: String) {
        self.retirement_review = Some(digest);
    }
    pub(super) fn clear_retirement_review(&mut self) {
        self.retirement_review = None;
    }
    pub(super) fn take_retirement_review(&mut self, digest: &str) -> bool {
        self.retirement_review.take().as_deref() == Some(digest)
    }

    pub(super) fn editing_file(&self,id:&str,path:&str)->bool{
        self.selected.as_ref().is_some_and(|(s,_)|s==id) && self.selected_file.as_deref()==Some(path)
    }
    pub(super) fn pending_review(&self) -> Option<&Value> {
        self.pending_review.as_ref()
    }
    pub(super) fn cold_edit_review(&self, request: &Value) -> Option<(&str, &str)> {
        if self.source_seen
            || request["operation"] != "save"
            || !self.matches_selection_revision(request)
            || !(exact(
                request,
                &["operation", "revision", "id", "draftHash", "text"],
            ) || exact(
                request,
                &["operation", "revision", "id", "draftHash", "text", "file"],
            ))
        {
            return None;
        }
        let (id, hash) = self.selected.as_ref()?;
        let file = self.selected_file.as_deref()?;
        if request["id"].as_str() != Some(id)
            || request["draftHash"].as_str() != Some(hash)
            || request
                .get("file")
                .map_or(Some("index.html"), Value::as_str)
                != Some(file)
            || !request["text"].is_string()
        {
            return None;
        }
        Some((file, self.bundle_revision.as_deref()?))
    }
    pub(super) fn needs_cold_open_check(&self) -> bool {
        !self.native_opened
    }
    pub(super) fn replaced_page(&self, request: &Value) -> bool {
        !self.current_file_page(request)
    }
    pub(super) fn stale(&mut self) {
        self.page = None;
        self.retirement_review = None;
    }

    pub(super) fn source_result(
        &mut self,
        request: &Value,
        result: &Result<Value, super::HostError>,
    ) {
        self.source_seen = true;
        if let Ok(receipt) = result {
            self.pending_review = None;
            if matches!(
                request["operation"].as_str(),
                Some("open" | "create" | "save" | "openFile" | "updateMetadata")
            ) {
                self.bundle_revision = None;
            }
            self.observe(request, receipt);
        } else {
            if matches!(
                result,
                Err(super::HostError::Stale | super::HostError::UnknownOutcome)
            ) || matches!(request["operation"].as_str(), Some("files" | "open"))
            {
                self.page = None;
            }
            // A failed handoff cannot release the first native admission. The
            // next dependent operation must present the identical review.
            if matches!(result, Err(super::HostError::UnknownOutcome))
                || request["operation"] == "open"
            {
                self.selected = None;
                self.selected_file = None;
                self.bundle_revision = None;
                if let Some(review) = self.pending_review.as_mut() {
                    review["selection"] = Value::Null;
                }
            }
        }
    }

    pub(super) fn cold_list(&mut self, bytes: Option<&[u8]>) -> Option<Value> {
        if self.source_seen || self.revision.is_some() {
            return None;
        }
        let result = sites_library::initial_list(bytes)?;
        self.observe(&json!({"operation":"list"}), &result);
        self.pending_review = Some(json!({"revision": result["revision"], "selection":null}));
        Some(result)
    }

    pub(super) fn selected_natively(
        &mut self,
        request: &Value,
        receipt: &Value,
        bundle_revision: &str,
    ) {
        self.observe(request, receipt);
        self.native_opened = true;
        self.bundle_revision = Some(bundle_revision.to_owned());
        self.pending_review = Some(json!({"revision":receipt["revision"],"selection":{
            "id":receipt["item"]["id"], "draftHash":receipt["item"]["draftHash"], "file":receipt["file"], "bundleRevision":bundle_revision
        }}));
    }

    pub(super) fn current_file_page(&self, request: &Value) -> bool {
        self.page.as_ref().is_some_and(|page| {
            request["pageId"].as_str() == Some(&page.id)
                && request["file"]
                    .as_str()
                    .is_some_and(|file| page.files.iter().any(|name| name == file))
        })
    }

    pub(super) fn listed_asset(&self, asset: &Value, path: &str) -> bool {
        self.page.as_ref().is_some_and(|page| {
            asset["pageId"].as_str() == Some(&page.id)
                && page.assets.iter().any(|(name, bytes)| {
                    name == path && asset["bytes"].as_u64() == Some(*bytes)
                })
        })
    }

    pub(super) fn other_active(&self, bytes: Option<&[u8]>, id: &str) -> Option<(String, String)> {
        let saved: Value = serde_json::from_slice(bytes?).ok()?;
        let active = saved["activeId"].as_str()?;
        if active == id {
            return None;
        }
        let row = saved["sites"]
            .as_array()?
            .iter()
            .find(|row| row["item"]["id"].as_str() == Some(active))?;
        Some((
            active.to_owned(),
            row["item"]["draftHash"].as_str()?.to_owned(),
        ))
    }

    pub(super) fn open_draft(
        &mut self,
        request: &Value,
        item: &Value,
        bytes: &[u8],
    ) -> Option<Value> {
        self.open_editor_draft(request,item,bytes,false)
    }
    pub(super) fn open_editor_draft(&mut self,request:&Value,item:&Value,bytes:&[u8],local:bool)->Option<Value>{
        let operation = request["operation"].as_str()?;
        let requested = if operation == "files" {
            None
        } else {
            Some(request["file"].as_str().unwrap_or("index.html"))
        };
        let revision = format!("{:x}", Sha256::digest(bytes));
        if operation != "open"
            && self
                .bundle_revision
                .as_ref()
                .is_some_and(|prior| prior != &revision)
        {
            return None;
        }
        let mut assets = Vec::new();
        let bundle = if local && operation == "files" {
            sites_bundle::scan_editor(bytes, item["draftHash"].as_str()?, None, |name, data, _| {
                assets.push((name.to_owned(), data.len()));
                Some(())
            })?
        } else {
            sites_bundle::read_editor_draft(bytes,item["draftHash"].as_str()?,requested,local)?
        };
        if operation == "files" {
            let offset = usize::try_from(request["offset"].as_u64()?).ok()?;
            if offset >= 200 || offset % 8 != 0 || (offset != 0 && offset >= bundle.editable.len())
            {
                return None;
            }
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).ok()?;
            random[6] = random[6] & 0x0f | 0x40;
            random[8] = random[8] & 0x3f | 0x80;
            let raw = u128::from_be_bytes(random);
            let page = format!(
                "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                raw >> 96,
                (raw >> 80) as u16,
                (raw >> 64) as u16,
                (raw >> 48) as u16,
                raw & 0xffff_ffff_ffff
            );
            let files: Vec<_> = bundle
                .editable
                .iter()
                .skip(offset)
                .take(8)
                .map(|(path, bytes)| json!({"path":path,"bytes":bytes}))
                .collect();
            let mut receipt = json!({"owner":{"id":item["id"],"revision":request["revision"],"draftHash":item["draftHash"]},
                "offset":offset,"total":bundle.editable.len(),"pageId":page,"files":files});
            if local {
                assets.retain(|(path,_)| !bundle.editable.iter().any(|(name,_)|name == path));
                assets.sort_unstable_by(|(a,_),(b,_)|a.encode_utf16().cmp(b.encode_utf16()));
                receipt["assets"] = Value::Array(assets.into_iter()
                    .map(|(path,bytes)|json!({"path":path,"bytes":bytes})).collect());
                receipt["totalBytes"] = json!(bundle.total);
            }
            self.observe(request, &receipt);
            self.bundle_revision = Some(revision);
            return Some(receipt);
        }
        let (file, text) = match bundle.file {
            sites_bundle::BundleFile::Text(text) => (requested, Some(text)),
            sites_bundle::BundleFile::Oversized
                if operation == "open"
                    && request.get("file").is_none()
                    && request.get("draftHash").is_some() =>
            {
                (None, None)
            }
            _ => return None,
        };
        let mut receipt = json!({"revision":request["revision"],"item":item,"file":file,"text":text,
            "hasStyles":bundle.editable.iter().any(|(path, _)|path=="styles.css")});
        if local {receipt["fileSha1"]=json!(bundle.file_sha1);}
        self.selected_natively(request, &receipt, &revision);
        Some(receipt)
    }

    pub(super) fn observe(&mut self, request: &Value, receipt: &Value) {
        let operation = request["operation"].as_str();
        if operation != Some("versionRead") {
            self.retirement_review = None;
        }
        match operation {
            Some("files") => {
                self.page = receipt["pageId"]
                    .as_str()
                    .zip(receipt["files"].as_array())
                    .map(|(id, files)| FilePage {
                        id: id.to_owned(),
                        files: files.iter().filter_map(|f| f["path"].as_str().map(str::to_owned)).collect(),
                        assets: receipt["assets"].as_array().into_iter().flatten()
                            .filter_map(|f| Some((f["path"].as_str()?.to_owned(), f["bytes"].as_u64()?)))
                            .collect(),
                    })
            }
            Some("open" | "create" | "save" | "updateMetadata" | "saveVersion" | "retireVersion") => self.page = None,
            _ => (),
        }
        let selects = matches!(
            operation,
            Some(
                "open"
                    | "create"
                    | "openFile"
                    | "save"
                    | "updateMetadata"
                    | "saveVersion"
                    | "retireVersion"
                    | "versions"
            )
        );
        if !selects && operation != Some("list") {
            return;
        }
        self.revision = match receipt.get("revision") {
            Some(Value::Null) if operation == Some("list") => Some(None),
            Some(value) if hash(value).is_ok() => value.as_str().map(|s| Some(s.to_owned())),
            Some(_) => None,
            None => None,
        };
        if selects {
            let selected = receipt["item"]["id"]
                .as_str()
                .zip(receipt["item"]["draftHash"].as_str())
                .map(|(id, draft_hash)| (id.to_owned(), draft_hash.to_owned()));
            if matches!(operation, Some("versions" | "saveVersion" | "retireVersion")) {
                if self.selected != selected {
                    self.selected_file = None;
                }
            } else {
                self.selected_file = receipt["file"].as_str().map(str::to_owned);
            }
            self.selected = selected;
        }
    }

    pub(super) fn admits(&self, request: &Value) -> bool {
        match request["operation"].as_str() {
            Some("list") => {
                (self.revision.is_some() || !self.source_seen) && exact(request, &["operation"])
            }
            Some("open") => {
                let base = ["operation", "revision", "id"];
                let mut keys = base.to_vec();
                if request.get("draftHash").is_some() {
                    keys.push("draftHash");
                }
                if request.get("file").is_some() {
                    keys.push("file");
                }
                exact(request, &keys)
                    && request.get("file").is_none_or(|file| {
                        matches!(file.as_str(), Some("index.html" | "styles.css"))
                    })
                    && self.matches_selection_revision(request)
            }
            Some("files" | "openFile") => {
                let allowed = if request["operation"] == "files" {
                    exact(
                        request,
                        &["operation", "revision", "id", "draftHash", "offset"],
                    )
                } else {
                    exact(
                        request,
                        &["operation", "revision", "id", "draftHash", "file", "pageId"],
                    ) && self.current_file_page(request)
                };
                allowed
                    && self.matches_selection_revision(request)
                    && self.selected.as_ref().is_some_and(|(id, draft)| {
                        request["id"].as_str() == Some(id)
                            && request["draftHash"].as_str() == Some(draft)
                    })
            }
            Some(operation @ ("versions" | "versionRead")) => {
                let allowed = if operation == "versions" {
                    exact(request, &["operation", "revision", "id", "draftHash"])
                } else {
                    exact(
                        request,
                        &[
                            "operation",
                            "revision",
                            "id",
                            "draftHash",
                            "versionId",
                            "versionHash",
                            "file",
                        ],
                    ) && request["file"].as_str().is_some_and(|file| {
                        matches!(file, "index.html" | "styles.css")
                            || self.selected_file.as_deref() == Some(file)
                    }) && request["versionId"].is_string()
                        && hash(&request["versionHash"]).is_ok()
                };
                allowed
                    && self
                        .revision
                        .as_ref()
                        .and_then(Option::as_ref)
                        .is_some_and(|revision| request["revision"].as_str() == Some(revision))
                    && self.selected.as_ref().is_some_and(|(id, draft_hash)| {
                        request["id"].as_str() == Some(id)
                            && request["draftHash"].as_str() == Some(draft_hash)
                    })
            }
            _ => false,
        }
    }
    fn matches_selection_revision(&self, request: &Value) -> bool {
        self.revision
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|revision| request["revision"].as_str() == Some(revision))
    }

    pub(super) fn draft_item(&self, request: &Value, bytes: Option<&[u8]>) -> Option<Value> {
        if !self.matches_revision(bytes) {
            return None;
        }
        let saved: Value = serde_json::from_slice(bytes?).ok()?;
        let row = saved["sites"].as_array()?.iter().find(|r| {
            r["item"]["id"] == request["id"]
                && request
                    .get("draftHash")
                    .is_none_or(|hash| r["item"]["draftHash"] == *hash)
        })?;
        sites_library::item(&row["item"])
    }

    pub(super) fn matches_revision(&self, bytes: Option<&[u8]>) -> bool {
        self.revision.as_ref().is_some_and(|revision| {
            bytes
                .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
                .as_ref()
                == revision.as_ref()
        })
    }

    pub(super) fn has_saved_version(&self, request: &Value, bytes: Option<&[u8]>) -> bool {
        if !self.matches_revision(bytes) {
            return false;
        }
        let Some(saved) = bytes.and_then(|b| serde_json::from_slice::<Value>(b).ok()) else {
            return false;
        };
        selected_record(&saved, request)
            .and_then(|r| r["versions"].as_array())
            .is_some_and(|versions| {
                versions
                    .iter()
                    .any(|v| v["id"] == request["versionId"] && v["hash"] == request["versionHash"])
            })
    }

    pub(super) fn project(&self, request: &Value, bytes: Option<&[u8]>) -> Option<Value> {
        let revision = self.revision.as_ref()?;
        if !self.matches_revision(bytes) {
            return None;
        }
        let Some(bytes) = bytes else {
            return Some(json!({"revision":null,"items":[],"activeId":null}));
        };
        // The original source admitted these exact bytes. Keep record order and
        // return only the public fields, including nulls for old optional fields.
        let saved: Value = serde_json::from_slice(bytes).ok()?;
        let records = saved["sites"].as_array()?;
        if request["operation"] == "list" {
            if !saved["activeId"].is_null()
                && !saved["activeId"].as_str().is_some_and(|id| id.len() == 36)
            {
                return None;
            }
            let items: Option<Vec<_>> = records
                .iter()
                .map(|r| sites_library::item(&r["item"]))
                .collect();
            return Some(json!({"revision":revision,"activeId":saved["activeId"],"items":items?}));
        }
        let record = selected_record(&saved, request)?;
        let versions: Option<Vec<_>> = record["versions"]
            .as_array()?
            .iter()
            .rev()
            .map(project_version)
            .collect();
        Some(
            json!({"revision":request["revision"],"item":sites_library::item(&record["item"])?,"versions":versions?}),
        )
    }
}

fn selected_record<'a>(saved: &'a Value, request: &Value) -> Option<&'a Value> {
    saved["sites"].as_array()?.iter().find(|r| {
        r["item"]["id"] == request["id"] && r["item"]["draftHash"] == request["draftHash"]
    })
}

fn safe_integer(value: &Value) -> Option<i64> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0).then_some(number as i64)
}

pub(super) fn project_version(row: &Value) -> Option<Value> {
    // Legacy optional fields were unconstrained on disk. Defer oversized
    // metadata to its existing framed route and normal view validation.
    if [("label", 640), ("createdAt", 64), ("status", 40)]
        .into_iter()
        .any(|(key, limit)| row[key].as_str().is_some_and(|value| value.len() > limit))
    {
        return None;
    }
    Some(json!({
        "id":row["id"].as_str()?, "hash":row["hash"].as_str()?, "number":safe_integer(&row["number"])?,
        "label":row["label"].as_str(), "createdAt":row["createdAt"].as_str(),
        "bytes":safe_integer(&row["bytes"]), "fileCount":safe_integer(&row["fileCount"]), "status":row["status"].as_str()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_sites_cold_browsing_binds_the_exact_reviewed_file_before_handoff() {
        let id = "f4229054-3278-4f43-832b-54dc1aad18f4";
        let draft = "894457e8bf04f5217447b75c146d0a295cc0e34052f481d3cbc889ce14e70cb6";
        let item =
            json!({"id":id,"title":"Café","slug":"cafe-test","description":"","draftHash":draft});
        let bundle = serde_json::to_vec(&json!({"files":[
            {"path":"index.html","data":"PHA+Y2Fmw6k8L3A+"},{"path":"assets/\u{e000}.png","data":"/wAH"},
            {"path":"assets/😀.css","data":"77u/YXt9"}
        ]})).unwrap();
        let library = serde_json::to_vec(
            &json!({"version":1,"activeId":null,"sites":[{"item":item,"versions":[]}]}),
        )
        .unwrap();
        let mut binding = SitesReadBinding::default();
        let list = binding.cold_list(Some(&library)).unwrap();
        assert!(binding.cold_list(Some(b"changed")).is_none());
        let revision = list["revision"].as_str().unwrap();
        let open = json!({"operation":"open","revision":revision,"id":id,"draftHash":draft});
        let selected = binding.draft_item(&open, Some(&library)).unwrap();
        assert!(binding.admits(&open));
        assert_eq!(
            binding.open_draft(&open, &selected, &bundle).unwrap()["text"],
            "<p>café</p>"
        );
        let files =
            json!({"operation":"files","revision":revision,"id":id,"draftHash":draft,"offset":0});
        let first = binding.open_draft(&files, &selected, &bundle).unwrap();
        let second = binding.open_draft(&files, &selected, &bundle).unwrap();
        assert_eq!(
            second["files"],
            json!([{"path":"assets/😀.css","bytes":6},{"path":"index.html","bytes":12}])
        );
        let mut file = json!({"operation":"openFile","revision":revision,"id":id,"draftHash":draft,"file":"assets/😀.css","pageId":first["pageId"]});
        assert!(binding.replaced_page(&file));
        file["pageId"] = second["pageId"].clone();
        assert!(binding.admits(&file));
        assert_eq!(
            binding.open_draft(&file, &selected, &bundle).unwrap()["text"],
            "a{}"
        );
        assert_eq!(
            binding.pending_review().unwrap(),
            &json!({"revision":revision,"selection":{
            "id":id,"draftHash":draft,"file":"assets/😀.css","bundleRevision":format!("{:x}",Sha256::digest(&bundle))}})
        );
        assert!(!binding.source_seen);
        let mut edit=json!({"operation":"save","revision":revision,"id":id,"draftHash":draft,"file":"assets/😀.css","text":"body {}"});
        assert_eq!(binding.cold_edit_review(&edit).map(|(path,_)|path),Some("assets/😀.css"));
        edit["file"]=json!("index.html");
        assert!(binding.cold_edit_review(&edit).is_none());
        edit["file"]=json!("assets/😀.css");
        edit["revision"]=json!("wrong");
        assert!(binding.cold_edit_review(&edit).is_none());
        edit["revision"]=json!(revision);
        binding.source_seen=true;
        assert!(binding.cold_edit_review(&edit).is_none());
    }

    #[test]
    fn ordinary_sites_reads_preserve_selected_site_history_and_detect_stale_bytes() {
        let id = "f4229054-3278-4f43-832b-54dc1aad18f4";
        let active_id = "a8de53c8-34f1-47fa-8762-8e45f371c006";
        let draft = "a".repeat(64);
        let item = json!({"id":id,"title":"Café","description":"Private draft","draftHash":draft});
        let active = json!({"id":active_id,"title":"Active","description":"","draftHash":draft});
        let mut stored = item.clone();
        stored["remoteId"] = json!("local-only metadata");
        let version = json!({"id":active_id,"number":1,"hash":draft});
        let recent =
            json!({"id":id,"number":2,"hash":draft,"label":"更新","bytes":45,"fileCount":1});
        let saved = json!({"version":1,"activeId":active_id,"sites":[
            {"item":active,"versions":[]},{"item":stored,"versions":[version,recent]}
        ]});
        let bytes = serde_json::to_vec(&saved).unwrap();
        let revision = format!("{:x}", Sha256::digest(&bytes));
        let list = json!({"operation":"list"});
        let history = json!({"operation":"versions","revision":revision,"id":id,"draftHash":draft});
        let mut binding = SitesReadBinding::default();
        assert!(binding.admits(&list));
        binding.observe(&list, &json!({"revision":null,"activeId":null,"items":[]}));
        assert_eq!(
            binding.project(&list, None),
            Some(json!({"revision":null,"activeId":null,"items":[]}))
        );
        assert_eq!(binding.project(&list, Some(&bytes)), None);
        binding.observe(&list, &json!({"revision":revision}));
        assert!(binding.admits(&list));
        assert_eq!(
            binding.project(&list, Some(&bytes)),
            Some(json!({"revision":revision,"activeId":active_id,"items":[active,item]}))
        );
        assert!(!binding.admits(&history));
        binding.observe(
            &json!({"operation":"openFile"}),
            &json!({"revision":revision,"item":item,"file":"css/theme.css"}),
        );
        assert!(binding.admits(&history));
        assert_eq!(
            binding.project(&history, Some(&bytes)),
            Some(json!({"revision":revision,"item":item,"versions":[
                {"id":id,"number":2,"hash":draft,"label":"更新","createdAt":null,"bytes":45,"fileCount":1,"status":null},
                {"id":active_id,"number":1,"hash":draft,"label":null,"createdAt":null,"bytes":null,"fileCount":null,"status":null}
            ]}))
        );
        let mut wrong_site = history.clone();
        wrong_site["id"] = json!(active_id);
        assert!(!binding.admits(&wrong_site));
        assert!(binding.project(&history, Some(b"changed")).is_none());
        let mut file = json!({"operation":"versionRead","revision":revision,"id":id,"draftHash":draft,
            "versionId":active_id,"versionHash":draft,"file":"css/theme.css"});
        assert!(binding.admits(&file) && binding.has_saved_version(&file, Some(&bytes)));
        assert!(!binding.has_saved_version(&file, Some(b"changed")));
        file["versionId"] = json!("unreviewed version");
        assert!(!binding.has_saved_version(&file, Some(&bytes)));
        file["file"] = json!("css/other.css");
        assert!(!binding.admits(&file));
    }
}
