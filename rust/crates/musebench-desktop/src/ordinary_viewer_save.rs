//! Save the bytes captured for the open preview after a native destination choice.
use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, DocumentCopy};
use std::io::{Read, Seek, SeekFrom, Write};

const CANCELLED: &str = "Saving the original file was cancelled.";
const WRITE_ERROR: &str = "Could not confirm the saved copy. Check the chosen destination.";

fn write_copy(
    source: &Snapshot,
    file: &mut File,
    current: impl Fn() -> bool,
    confirm_owner: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    if !current() {
        return Err(CANCELLED);
    }
    // Never overwrite existing content: an in-memory rollback cannot survive a
    // process interruption. The retained handle is exclusive during this check.
    if file.metadata().map_err(|_| WRITE_ERROR)?.len() != 0 {
        return Err("Choose a new or empty destination; existing files are not overwritten.");
    }
    file.rewind().map_err(|_| WRITE_ERROR)?;
    let result = (|| {
        for chunk in source.original.chunks(64 * 1024) {
            if !current() {
                return Err(CANCELLED);
            }
            file.write_all(chunk).map_err(|_| WRITE_ERROR)?;
        }
        if !current() {
            return Err(CANCELLED);
        }
        file.set_len(source.original.len() as u64)
            .map_err(|_| WRITE_ERROR)?;
        file.sync_all().map_err(|_| WRITE_ERROR)?;
        file.seek(SeekFrom::Start(0)).map_err(|_| WRITE_ERROR)?;
        let mut digest = Sha256::new();
        let mut buf = [0_u8; 64 * 1024];
        let mut verified = 0usize;
        loop {
            if !current() { return Err(CANCELLED); }
            let n = file.read(&mut buf).map_err(|_| WRITE_ERROR)?;
            if n == 0 { break; }
            verified = verified.checked_add(n).ok_or(WRITE_ERROR)?;
            if verified > source.original.len() { return Err(WRITE_ERROR); }
            digest.update(&buf[..n]);
        }
        if verified != source.original.len() || format!("{:x}", digest.finalize()) != source.sha {
            return Err(WRITE_ERROR);
        }
        if !current() || !confirm_owner() {
            return Err(CANCELLED);
        }
        Ok(())
    })();
    if result.is_err() {
        file.set_len(0)
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE_ERROR)?;
    }
    result
}
impl OrdinaryStartupView {
    /// Save the frozen visible draft or one reviewed historical version.
    /// The source file can be missing. This never updates the recovery slot.
    pub(super) fn save_project_text_copy(
        &mut self, text: String, current: impl Fn(&Self, &App) -> bool + 'static,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        use crate::platform_runtime::chosen::ProjectTextCopy;
        use zeroize::Zeroizing;
        if self.closing || self.section != Section::Code || !w.is_visible() || !w.is_window_active()
            || self.selected.is_none() || self.selected != self.saved.sidebar.active
            || !current(self,cx) || text.len()>1024*1024 { return; }
        let selected=self.selected.clone();
        let profile=self.saved.profile.clone();
        let Some(view)=self.document_viewer.as_mut().filter(|v|!v.pending && !v.saving) else {return;};
        let Some(owner)=view.project.as_ref().and_then(|p|p.owner.clone()) else {return;};
        let Ok(mut chooser)=Chooser::<ProjectTextCopy>::save_text(w,cx) else {
            view.notice="The text copy dialog could not open.".into();
            cx.notify();
            return;
        };
        let serial=view.serial;
        let live=view.live.clone();
        let body=Arc::new(Zeroizing::new(text));
        let until=Instant::now()+Duration::from_secs(120);
        view.saving=true;
        view.notice="Choose a new .txt file for the unencrypted text copy.".into();
        cx.notify();
        cx.spawn_in(w,async move|this,cx|{
            let mut outcome=Err("Copy cancelled. The project and its recovery record are unchanged.");
            let mut expired=false;
            let authorized=|v:&Self,cx:&App| {
                !v.closing && v.section==Section::Code && v.selected==selected
                    && v.saved.sidebar.active==selected && Arc::ptr_eq(&profile,&v.saved.profile)
                    && live.load(Ordering::Acquire) && Instant::now()<until && current(v,cx)
                    && v.document_viewer.as_ref().is_some_and(|doc|doc.serial==serial && doc.saving &&
                        doc.project.as_ref().and_then(|p|p.owner.as_ref()).is_some_and(|o|Arc::ptr_eq(o,&owner)))
            };
            loop {
                let step=this.update_in(cx,|v,w,cx|{
                    let valid=!expired && authorized(v,cx);
                    expired|=!valid;
                    let choice=chooser.poll(valid,w,cx);
                    if matches!(&choice,Choice::Selected(..)) && (!w.is_visible() || !w.is_window_active()) {
                        expired=true;
                        chooser.finish();
                        return Choice::Cancelled;
                    }
                    choice
                });
                match step {
                    Ok(Choice::Selected(mut file,grant))=>{
                        let retained=owner.clone();
                        let active=live.clone();
                        // Owner verification can wait on the database. Return to the
                        // live window for final admission after that wait, before writing.
                        let checked=cx.background_executor().spawn(async move {
                            let budget=Deadline::new(active);
                            project::verify(&retained,&budget).is_ok()
                        }).await;
                        let admitted=checked && this.update_in(cx,|v,w,cx|{
                            w.is_visible() && w.is_window_active() && authorized(v,cx)
                        }).unwrap_or(false);
                        if !admitted {
                            outcome=Err("Selection changed. No text was written. An empty file may remain.");
                            chooser.finish();
                            continue;
                        }
                        let payload=body.clone();
                        let active=live.clone();
                        outcome=cx.background_executor().spawn(async move {
                            let budget=Deadline::new(active);
                            let valid=||budget.check().is_ok() && grant.is_current() && Instant::now()<until;
                            let stale="Selection expired. Check the destination for an empty file.";
                            let unknown="Copy could not be verified. Inspect the chosen file before trying again.";
                            if !valid() { return Err(stale); }
                            if file.metadata().map_err(|_|unknown)?.len()!=0 {
                                return Err("Choose a new or empty destination; existing files are not overwritten.");
                            }
                            for chunk in payload.as_bytes().chunks(64*1024) {
                                if !valid() {return Err(unknown);}
                                file.write_all(chunk).map_err(|_|unknown)?;
                            }
                            file.sync_all().map_err(|_|unknown)?;
                            file.rewind().map_err(|_|unknown)?;
                            let mut bytes=Zeroizing::new(Vec::new());
                            (&mut file).take(payload.len() as u64+1).read_to_end(&mut bytes).map_err(|_|unknown)?;
                            if bytes.as_slice()!=payload.as_bytes() || !valid(){return Err(unknown);}
                            musebench_platform::windows_services::commit_terminal_output(file)
                                .map_err(|_|unknown)?;
                            Ok(payload.len())
                        }).await;
                        chooser.finish();
                    }
                    Ok(Choice::Closed)|Err(_)=>break,
                    Ok(Choice::Cancelled) if expired||chooser.failed()=>{
                        outcome=Err("The selection expired or the file could not be created. Check for an empty file and choose a new name.");
                    }
                    Ok(Choice::Pending|Choice::Cancelled)=>{}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _=this.update(cx,|v,cx|{
                if let Some(doc)=v.document_viewer.as_mut().filter(|d|d.serial==serial && d.saving){
                    doc.saving=false;
                    doc.notice=match outcome {
                        Ok(n)=>format!("Verified a new {n}-byte plain text copy. Project and recovery data are unchanged."),
                        Err(reason)=>reason.into(),
                    };
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn save_document_copy(&mut self, replace_existing: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self
            .document_viewer
            .as_mut()
            .filter(|v| v.text_edit.is_none() && !v.pending && !v.saving)
        else {
            return;
        };
        let Some(doc) = view.snapshot.clone() else {
            return;
        };
        let Ok(mut chooser) = Chooser::<DocumentCopy>::save_original(&doc.name, w, cx) else {
            view.notice = "The save dialog could not open.".into();
            cx.notify();
            return;
        };
        let owner = view.project.as_ref().and_then(|p| p.owner.clone());
        let live = view.live.clone();
        let serial = view.serial;
        view.saving = true;
        let profile = self.saved.profile.clone();
        view.notice = if replace_existing {
            "Choose a file to replace. Work keeps recovery data if interrupted."
        } else {
            "Choose a new filename for the original file. To overwrite an existing document, use Replace instead."
        }.into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let mut outcome = Err(CANCELLED);
            loop {
                let step = this.update_in(cx, |this, w, cx| {
                    let valid = !this.closing
                        && this.document_viewer.as_ref().is_some_and(|v| {
                            v.serial == serial
                                && v.snapshot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &doc))
                                && v.live.load(Ordering::Acquire)
                        });
                    chooser.poll(valid, w, cx)
                });
                match step {
                    Ok(Choice::Selected(destination, grant)) => {
                        let profile = profile.clone();
                        let source = doc.clone();
                        let retained = owner.clone();
                        let active = live.clone();
                        outcome = cx
                            .background_executor()
                            .spawn(async move {
                                let budget = Deadline::new(active.clone());
                                if let Some(owner) = &retained {
                                    project::verify(owner, &budget)?;
                                }
                                use musebench_platform::windows_services::{DocumentDestination, commit_terminal_output};
                                if replace_existing {
                                    let DocumentDestination::Existing(mut file) = destination else {
                                        return Err("Choose an existing document to replace.");
                                    };
                                    use musebench_platform::ordinary_profile::{OrdinaryWorkLibrary, WorkSaveError};
                                    let work = OrdinaryWorkLibrary::open(profile)
                                        .map_err(|_| "Could not open Work recovery storage.")?;
                                    return work.replace_reviewed_document(
                                        &source.original,
                                        &source.sha,
                                        &mut file,
                                        || active.load(Ordering::Acquire) && grant.is_current(),
                                        || retained.as_ref().is_none_or(|owner| {
                                            project::verify(owner, &budget).is_ok()
                                        }),
                                    ).map(|_| ()).map_err(|error| match error {
                                        WorkSaveError::Unknown => "Check the destination and Review retained export backups in Work.",
                                        _ => "Replacement cancelled or unavailable. Choose an existing nonempty file up to 256 MiB.",
                                    });
                                }
                                let DocumentDestination::Fresh(mut file) = destination else {
                                    return Err("Choose a new filename. The existing file was left unchanged.");
                                };
                                write_copy(
                                    &source,
                                    &mut file,
                                    || active.load(Ordering::Acquire) && grant.is_current(),
                                    || {
                                        retained.as_ref().is_none_or(|owner| {
                                            project::verify(owner, &budget).is_ok()
                                        })
                                    },
                                )?;
                                if !active.load(Ordering::Acquire) || !grant.is_current() {
                                    return Err(CANCELLED);
                                }
                                commit_terminal_output(file).map_err(|_| WRITE_ERROR)
                            })
                            .await;
                        chooser.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        outcome = Err("The selected destination could not be opened.");
                    }
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor()
                    .timer(Duration::from_millis(35))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                let Some(v) = this.document_viewer.as_mut().filter(|v| {
                    v.serial == serial
                        && v.snapshot
                            .as_ref()
                            .is_some_and(|snap| Arc::ptr_eq(snap, &doc))
                }) else {
                    return;
                };
                v.saving = false;
                v.notice = match outcome {
                    Ok(()) => format!("Saved the original {} ({} bytes).", doc.name, doc.bytes),
                    Err(reason) => reason.to_owned(),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
pub(super) fn check_fixture_copy(root: &std::path::Path, budget: &Deadline) {
    use std::fs::{OpenOptions, read, write};
    use std::sync::atomic::AtomicUsize;
    let token = NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed);
    let from = root.join(format!("source-copy-{}-{token}.txt", std::process::id()));
    let to = root.join(format!(
        "destination-copy-{}-{token}.txt",
        std::process::id()
    ));
    let originally_chosen = "BOM-free, bound bytes ðÅ¸ª¶\r\n".repeat(9000).into_bytes();
    let previous = b"Existing approved destination.";
    write(&from, &originally_chosen).unwrap();
    let snapshot = Snapshot::from_held(File::open(&from).unwrap(), budget).unwrap();
    write(&from, b"Later source edit.").unwrap();
    let mut output = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&to)
        .unwrap();
    output.write_all(previous).unwrap();
    assert!(write_copy(&snapshot, &mut output, || true, || true).is_err());
    assert_eq!(read(&to).unwrap(), previous);
    output.set_len(0).unwrap();
    let calls = AtomicUsize::new(0);
    assert_eq!(
        write_copy(
            &snapshot,
            &mut output,
            || calls.fetch_add(1, Ordering::Relaxed) < 3,
            || true
        ),
        Err(CANCELLED)
    );
    assert_eq!(read(&to).unwrap(), b"");
    assert_eq!(
        write_copy(&snapshot, &mut output, || true, || false),
        Err(CANCELLED)
    );
    assert_eq!(read(&to).unwrap(), b"");
    let readback_calls = AtomicUsize::new(0);
    let through_first_read = snapshot.original.len().div_ceil(64 * 1024) + 3;
    assert_eq!(
        write_copy(&snapshot, &mut output,
            || readback_calls.fetch_add(1, Ordering::Relaxed) < through_first_read,
            || true),
        Err(CANCELLED)
    );
    assert_eq!(read(&to).unwrap(), b"");
    write_copy(&snapshot, &mut output, || true, || true).unwrap();
    assert_eq!(read(&to).unwrap(), originally_chosen);
    assert_eq!(read(&from).unwrap(), b"Later source edit.");
}
