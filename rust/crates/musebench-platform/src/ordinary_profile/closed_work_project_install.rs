use super::rebase::{Blob, Project};
use super::*;
use serde_json::json;
use std::io::Write;

pub(in super::super) struct Journal {
    pub snapshots: Vec<(u64, Vec<u8>)>,
    pub head: u64,
    pub pointer: Vec<u8>,
    pub backup: Option<Vec<u8>>,
}
pub(in super::super) struct DraftFiles {
    pub journal: Journal,
    pub manifest: Vec<u8>,
    pub package: Vec<u8>,
    pub digest: String,
}
fn encode(v: &Value) -> Result<Vec<u8>> {
    musebench_core::work::json::js_stringify(v)
        .map(String::into_bytes)
        .map_err(|_| Compatibility)
}
impl Project {
    pub(in super::super) fn prepare(
        &self,
        previous: &[u8],
        owner: &create::controller::Owners,
    ) -> Result<DraftFiles> {
        use musebench_core::work::{
            document_create::{blank, BlankKind},
            document_journal::{plan, EditOrigin},
        };
        let mut docs = self.versions.iter().enumerate();
        let (_, first) = docs.next().ok_or(Rejected)?;
        let kind = BlankKind::ALL
            .into_iter()
            .find(|k| first["kind"] == k.key())
            .ok_or(Rejected)?;
        let title = first["title"].as_str().ok_or(Rejected)?;
        let base = blank(
            previous,
            kind,
            "Untitled work",
            owner.item,
            vec![save::random_uuid()?, save::random_uuid()?],
            owner.project,
            owner.task,
            owner.at,
        )
        .ok_or(Compatibility)?;
        let capture = |doc: &Value, rev: u64| -> Result<Vec<u8>> {
            if doc["id"] != owner.item || doc["kind"] != kind.key() {
                return Err(Rejected);
            }
            let mut v = doc.clone();
            v["revision"] = rev.into();
            v["createdAt"] = owner.at.into();
            v["updatedAt"] = owner.at.into();
            let verified =
                musebench_core::work::validate_work_document(&v).map_err(|_| Compatibility)?;
            let bytes = encode(&verified)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(Compatibility);
            }
            Ok(bytes)
        };
        let snapshot = capture(first, 0)?;
        let mut digest = hex(&Sha256::digest(&snapshot));
        let mut first_pointer: Value =
            serde_json::from_slice(&base.pointer).map_err(|_| Rejected)?;
        let e = &mut first_pointer["history"][0];
        e["title"] = title.into();
        e["hash"] = digest.clone().into();
        e["file"] = format!("r0-{digest}.json").into();
        e["bytes"] = snapshot.len().into();
        let mut journal = Journal {
            snapshots: vec![(0, snapshot)],
            head: 0,
            pointer: encode(&first_pointer)?,
            backup: None,
        };
        // A transferred document already has its own validated title, including authored whitespace.
        let mut library: Value = serde_json::from_slice(&base.manifest).map_err(|_| Compatibility)?;
        library["items"].as_array_mut().and_then(|items| items.last_mut())
            .ok_or(Compatibility)?["item"]["title"] = title.into();
        let mut manifest = encode(&library)?;
        let mut prior = title;
        for (n, doc) in docs {
            let rev = n as u64;
            let title = doc["title"].as_str().ok_or(Rejected)?;
            let snapshot = capture(doc, rev)?;
            digest = hex(&Sha256::digest(&snapshot));
            let next = plan(
                &manifest,
                &journal.pointer,
                owner.item,
                rev - 1,
                rev,
                owner.at,
                kind.key(),
                prior,
                title,
                &digest,
                snapshot.len() as u64,
                EditOrigin::Import,
            )
            .ok_or(Compatibility)?;
            journal.snapshots.push((rev, snapshot));
            journal.head = rev;
            journal.backup = Some(next.backup);
            journal.pointer = next.pointer;
            manifest = next.manifest;
            prior = title;
            if n + 1 == self.versions.len() {
                journal.snapshots.retain(|(r, b)| {
                    next.kept_files
                        .contains(&format!("r{r}-{:x}.json", Sha256::digest(b)))
                });
            }
        }
        Ok(DraftFiles {
            journal,
            manifest,
            package: base.package,
            digest,
        })
    }
    pub(in super::super) fn write_media(
        &self,
        lease: &OrdinaryWorkWriteLease,
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<File>> {
        if self.media.is_empty()&&self.report.is_none(){return Ok(Vec::new());}
        if !current(){return Err(Rejected);}
        let studio=create::child(&lease.held[0],"studio",false)?;
        let mut held=Vec::new();
        if let Some(report)=&self.report{
            let dir=create::child(&studio,"conversion-reports",false)?;
            let envelope=json!({"version":1,"itemId":lease.item_id,"createdAt":save::utc(),"report":report});
            let leaf=format!("{:x}.json",Sha256::digest(&lease.item_id));
            held.push(create::create_bytes(&dir,&leaf,&encode(&envelope)?)?);
            dir.revalidate()?;
        }
        if self.media.is_empty(){return Ok(held);}
        let projects = create::child(&studio, "assets", false)?;
        let item = create::child(&projects, &lease.item_id, true)?;
        let assets = create::child(&item, "assets", true)?;
        let src = create::child(&assets, "originals", true)?;
        let mut thumbs = None;
        let mut catalog = json!({"version":1,"assets":[],"history":[],"library":{}});
        let at = save::utc();
        for m in &self.media {
            if !current() {
                return Err(Rejected);
            }
            let r = &m.record;
            let digest = r["hash"].as_str().ok_or(Rejected)?;
            let name = r["storageRef"]
                .as_str()
                .and_then(|v| v.strip_prefix("originals/"))
                .filter(|n| n.starts_with(&format!("{digest}.")) && !n.contains(['\\', '/']))
                .ok_or(Rejected)?;
            let mut file = nt_open_shared_inner(Some(&src.file), name, true, true, Some(1), true)?;
            let total = r["bytes"].as_u64().ok_or(Rejected)?;
            let mut sh = Sha256::new();
            let copy = (|| -> Result<()> {
                match &m.original {
                    Blob::Memory(bytes) => {
                        sh.update(bytes);
                        file.write_all(bytes).map_err(|_| Rejected)?;
                    }
                    Blob::File(original) => {
                        if original.bytes != total {
                            return Err(Rejected);
                        }
                        let mut pos = 0;
                        let mut buf = [0u8; 65536];
                        while pos < total {
                            if !current() {
                                return Err(Rejected);
                            }
                            let count = ((total - pos).min(buf.len() as u64)) as usize;
                            let n = original
                                .file
                                .seek_read(&mut buf[..count], pos)
                                .map_err(|_| Rejected)?;
                            if n == 0 {
                                return Err(Rejected);
                            }
                            sh.update(&buf[..n]);
                            file.write_all(&buf[..n]).map_err(|_| Rejected)?;
                            pos += n as u64;
                        }
                    }
                }
                if file.metadata().map_err(|_| Rejected)?.len() != total
                    || hex(&sh.finalize()) != digest
                {
                    return Err(Rejected);
                }
                file.sync_all().map_err(|_| Rejected)?;
                if hex(&media::digest_file(&file, total)?) != digest {
                    return Err(Rejected);
                }
                Ok(())
            })();
            if let Err(e) = copy {
                let _ = mark_delete_on_close(&file);
                return Err(e);
            }
            held.push(file);
            if let Some(t) = &m.thumb {
                if thumbs.is_none() {
                    thumbs = Some(create::child(&assets, "thumbnails", true)?);
                }
                held.push(create::create_bytes(
                    thumbs.as_ref().unwrap(),
                    &format!("{digest}.png"),
                    t,
                )?);
            }
            let key = r["id"].as_str().ok_or(Rejected)?;
            catalog["assets"].as_array_mut().unwrap().push(r.clone());
            catalog["library"][key] = json!({"addedAt":at,"favorite":false});
        }
        held.push(create::create_bytes(
            &assets,
            "catalog.json",
            &encode(&catalog)?,
        )?);
        lease.revalidate()?;
        Ok(held)
    }
}
