use crate::ordinary_profile::{OrdinaryWorkLibrary, WorkSaveError};
use musebench_core::work::{json::js_stringify, legacy_artifact::Artifact};

#[derive(Default)]
struct SpaceWorkTransfer {
    library: Option<OrdinaryWorkLibrary>,
    catalog: Option<(String, u64)>,
    from_work: Option<(String, String)>,
    from_space: Option<SharedWorkPage>,
}
struct SharedWorkPage {
    room: String,
    serial: u64,
    id: String,
    revision: u64,
    hash: String,
}
fn work_sha(value: &Value) -> Option<String> {
    Some(format!(
        "{:x}",
        Sha256::digest(js_stringify(value).ok()?.as_bytes())
    ))
}
impl SharedWorkPage {
    fn from_read(reply: &Value) -> Option<Self> {
        let view = &reply["view"];
        Some(Self {
            room: view["activeId"].as_str()?.to_owned(),
            serial: view["serial"].as_u64()?,
            id: reply["source"]["id"].as_str()?.to_owned(),
            revision: reply["source"]["revision"].as_u64()?,
            hash: work_sha(&reply["artifact"])?,
        })
    }
}
impl OrdinaryLocalSpaces {
    fn transfer_work(&mut self, p: &Value, deadline: Instant) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        if Instant::now() >= deadline {
            return Err(Rejected);
        }
        let view = if let Some(guest) = &self.guest_session {
            guest.view.clone()
        } else if let SpacesLibrary::Snapshot { state, .. } = &self.library {
            state.clone()
        } else {
            return Err(Stale);
        };
        let room = view["activeId"].as_str().ok_or(Stale)?;
        let serial = view["serial"].as_u64().ok_or(Stale)?;
        if p["serial"] != serial || view["conflict"] == true {
            return Err(Stale);
        }
        if p["operation"] == "copyToWork" {
            if !exact(
                p,
                &["operation", "serial", "pageId", "expectedRevision", "team"],
            ) {
                return Err(Rejected);
            }
            let team = p["team"]
                .as_str()
                .filter(|s| {
                    matches!(
                        *s,
                        "finance"
                            | "operations"
                            | "marketing"
                            | "sales"
                            | "analytics"
                            | "engineering"
                    )
                })
                .ok_or(Rejected)?;
            let source = self.work_transfer.from_space.take().ok_or(Rejected)?;
            if source.room != room
                || source.serial != serial
                || p["pageId"] != source.id
                || p["expectedRevision"] != source.revision
            {
                return Err(Stale);
            }
            let mut work = OrdinaryWorkLibrary::from_roots(self.source.roots.clone());
            work.list("", None, None).map_err(|_| Rejected)?;
            let request = json!({"operation":"readArtifact","serial":serial,"pageId":source.id,"expectedRevision":source.revision});
            let mut checked = self.request_space(&request, deadline)?;
            if checked["source"]["id"] != source.id
                || checked["source"]["revision"] != source.revision
                || work_sha(&checked["artifact"]).as_ref() != Some(&source.hash)
            {
                return Err(Stale);
            }
            let bytes = js_stringify(&checked["artifact"]).map_err(|_| Stale)?;
            let artifact = Artifact::from_bytes(bytes.as_bytes()).map_err(|_| Stale)?;
            let id = work
                .copy_verified_legacy(team, &artifact, deadline)
                .map_err(|e| match e {
                    WorkSaveError::Unknown => UnknownOutcome,
                    _ => Stale,
                })?;
            checked["copied"] = json!({"id":id,"team":team,"title":artifact.title()});
            return Ok(checked);
        }
        if !matches!(
            view["snapshot"]["self"]["role"].as_str(),
            Some("owner" | "editor")
        ) {
            return Err(Rejected);
        }
        let work = self
            .work_transfer
            .library
            .get_or_insert_with(|| OrdinaryWorkLibrary::from_roots(self.source.roots.clone()));
        if p["operation"] == "listWork" && (exact(p, &["operation","serial","cursor"]) || exact(p,&["operation","serial","cursor","query"])) {
            let query=match p.get("query") {
                None=>"",
                Some(value)=>value.as_str().filter(|q| q.encode_utf16().count()<=500 && !q.contains('\0')).ok_or(Rejected)?,
            };
            let cursor = if p["cursor"].is_null() {
                None
            } else {
                if self
                    .work_transfer
                    .catalog
                    .as_ref()
                    .is_none_or(|(id, n)| id != room || *n != serial)
                {
                    return Err(Stale);
                }
                Some(p["cursor"].as_str().ok_or(Rejected)?)
            };
            self.work_transfer.from_work = None;
            let page = work.list_for_space(query,cursor).map_err(|_| Stale)?;
            self.work_transfer.catalog = Some((room.to_owned(), serial));
            let items = page
                .items
                .into_iter()
                .map(|r| json!({"id":r.id,"title":r.title,"kind":r.kind}))
                .collect::<Vec<_>>();
            return Ok(json!({"view":view,"work":{"items":items,"next":page.next_cursor,"query":query}}));
        }
        if self
            .work_transfer
            .catalog
            .as_ref()
            .is_none_or(|(id, n)| id != room || *n != serial)
        {
            return Err(Stale);
        }
        let id = p["workId"]
            .as_str()
            .filter(|id| library::uuid(id))
            .ok_or(Rejected)?;
        if p["operation"] == "reviewWork" && exact(p, &["operation", "serial", "workId"]) {
            if !work.is_listed_for_space(id) {return Err(Rejected);}
            let artifact = work.legacy_artifact(id).map_err(|_| Stale)?.into_value();
            self.work_transfer.from_work = Some((id.into(), work_sha(&artifact).ok_or(Rejected)?));
            return Ok(json!({"view":view,"work":{"id":id},"artifact":artifact}));
        }
        if p["operation"] != "publishWork"
            || !exact(
                p,
                &[
                    "operation",
                    "serial",
                    "workId",
                    "pageId",
                    "expectedRevision",
                ],
            )
        {
            return Err(Rejected);
        }
        let (issued, hash) = self.work_transfer.from_work.take().ok_or(Rejected)?;
        if issued != id {
            return Err(Stale);
        }
        let artifact = work
            .legacy_artifact(&issued)
            .map_err(|_| Stale)?
            .into_value();
        if work_sha(&artifact).as_ref() != Some(&hash) {
            return Err(Stale);
        }
        let reply = if self.guest_session.is_some() {
            self.guest_publish_artifact(p, &artifact, deadline)?
        } else {
            self.share_with_work(p, Some(&artifact), deadline)?
        };
        self.work_transfer = SpaceWorkTransfer {
            from_space: SharedWorkPage::from_read(&reply),
            ..Default::default()
        };
        if self.work_transfer.from_space.is_none() {
            return Err(UnknownOutcome);
        }
        Ok(reply)
    }
}
