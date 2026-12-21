use super::*;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use musebench_platform::{
    ordinary_profile::WorkSaveError,
    windows_services::NativeDroppedFile,
    services::{
        FileFilter, FilePurpose, PlatformOutcome, PlatformRequest,
        WORK_MEDIA_EXTENSIONS, WORK_MEDIA_SELECTION_LIMIT,
    },
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

#[path = "ordinary_startup_work_asset_browser.rs"]
mod browser;
#[path = "ordinary_startup_work_office_import.rs"]
mod office;
pub(crate) use office::{retained_word_layout, retained_word_parts};
pub(super) use office::{Kind as OfficeKind, Review as OfficeReview};
pub(super) use browser::Sources;

fn decode_subtitle_text(bytes: &[u8]) -> Result<String, &'static str> {
    const BAD_ENCODING: &str = "The subtitle text is malformed. Save it as UTF-8 or as UTF-16 with a byte-order mark, then select the file again.";
    if bytes.starts_with(&[0xff, 0xfe, 0x00, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0xfe, 0xff]) {
        return Err("UTF-32 subtitle files are unsupported. Save the file as UTF-8 or as UTF-16 with a byte-order mark.");
    }
    let utf16 = bytes.strip_prefix(&[0xff, 0xfe]).map(|body| (body, true))
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]).map(|body| (body, false)));
    let text = if let Some((body, little_endian)) = utf16 {
        if body.len() % 2 != 0 { return Err(BAD_ENCODING); }
        let units = body.chunks_exact(2).map(|pair| {
            let bytes = [pair[0], pair[1]];
            if little_endian { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) }
        });
        char::decode_utf16(units).collect::<Result<String, _>>().map_err(|_| BAD_ENCODING)?
    } else {
        std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .map(str::to_owned).map_err(|_| BAD_ENCODING)?
    };
    if text.contains('\0') {
        return Err("The subtitle text contains a null character. Check the encoding and save it as UTF-8 or BOM-marked UTF-16.");
    }
    Ok(text)
}

impl WorkBrowse {
    pub(super) fn media_controls(
        &self,
        mut body: Div,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let busy = self.busy || self.fenced || self.has_unsaved();
        body = body
            .child(
                Button::new("work.media.import")
                    .label("Import media")
                    .on_activate(
                        busy,
                        cx.listener(|view, _, w, cx| view.pick_work_media(None, w, cx)),
                    ),
            )
            .child(
                Button::new("work.media.manage")
                    .label(if self.media_sources.is_none() {
                        "Show managed media"
                    } else {
                        "Close managed media"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|view, _, w, cx| view.work.toggle_media(w, cx)),
                    ),
            );
        if self.selected.as_ref().is_some_and(|(_, _, doc)| doc.kind == "video") {
            body = body.child(Button::new("work.media.soundtrack")
                .label("Import audio from WebM or MKV")
                .on_activate(busy, cx.listener(|view, _, w, cx| {
                    let Some((id, revision, doc)) = &view.work.selected else { return; };
                    if doc.kind != "video" { return; }
                    let intake = Intake::Media { id: id.clone(), revision: *revision, title: doc.title.clone(),
                        kind: doc.kind.clone(), replace: None, soundtrack: true };
                    view.pick_work_input(intake, w, cx);
                })))
                .child("Saves a Vorbis or Opus soundtrack as a WAV asset. The original movie stays in place.");
        }
        let Some(list) = &self.media_sources else {
            return body;
        };
        let Some((item,revision,doc))=&self.selected else{return body;};
        body.child(list.controls(
            item,*revision,doc,self.objects.as_ref().and_then(objects::Panel::selected_block),
            self.busy
                || self.fenced
                || self.edit.is_some()
                || self.objects.as_ref().is_some_and(objects::Panel::has_draft),
            cx,
        ))
    }
    fn toggle_media(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        if self.media_sources.take().is_some() {
            cx.notify();
            return;
        }
        let Some((id, rev, _)) = &self.selected else {
            return;
        };
        let (id, revision) = (id.clone(), *rev);
        let owner = self.owner.clone();
        self.media_sources = Some(Sources::new(w, cx));
        let g = self.generation;
        self.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            owner
                .lock()
                .map_err(|_| WorkSaveError::Rejected)?
                .as_mut()
                .ok_or(WorkSaveError::Rejected)?
                .list_managed_assets(&id, revision)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.work.generation == g {
                    view.work.busy = false;
                    match result {
                        Ok(rows) => {
                            if let Some(s) = &mut view.work.media_sources {
                                s.rows = rows;
                            }
                        }
                        Err(_) => {
                            view.work.media_sources = None;
                            view.work.notice =
                                Some("Reopen this saved revision to review its media.".into())
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
#[derive(Clone)]
enum Intake{
    Office(OfficeKind),
    Subtitles {id:String,revision:u64},
    Project,
    Source(musebench_platform::ordinary_profile::LegacySourceWorkspace),
    Media {id:String,revision:u64,title:String,kind:String,replace:Option<(String,String)>,soundtrack:bool},
}
enum Imported {
    Office(Arc<OfficeReview>),
    Subtitles(String),
    Document(musebench_platform::ordinary_profile::WorkSaveReceipt,WorkDocumentRead,Option<musebench_platform::ordinary_profile::MediaBatchSummary>),
    Source(musebench_platform::ordinary_profile::LegacySourceWorkspace),
}
impl Intake{
    fn is_current(&self,work:&WorkBrowse)->bool{
        match self {
            Self::Office(_) => work.selected.is_none() && work.sources.is_none() && !work.has_unsaved(),
            Self::Source(workspace) => work.sources.as_ref().is_some_and(|p|p.workspace==*workspace),
            Self::Project => work.selected.is_none() && work.sources.is_none(),
            Self::Media{id,revision,..}|Self::Subtitles{id,revision} => work.selected.as_ref().is_some_and(|(i,r,_)|i==id&&r==revision)
        }
    }
}
impl OrdinaryStartupView {
    pub(super) fn pick_subtitles(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some((id,revision,doc))=&self.work.selected else{return;};
        if doc.kind=="video"{self.pick_work_input(Intake::Subtitles{id:id.clone(),revision:*revision},w,cx);}
    }
    pub(super) fn pick_work_source(&mut self,window:&mut Window,cx:&mut Context<Self>){
        let Some(panel)=&self.work.sources else{return;};
        if panel.workspace.sources.len()<8 && !panel.composing(window,cx){
            self.pick_work_input(Intake::Source(panel.workspace.clone()),window,cx);
        }
    }
    pub(super) fn pick_portable_work(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.work.selected.is_none(){self.pick_work_input(Intake::Project,window,cx);}
    }
    pub(super) fn pick_office_work(&mut self, kind: OfficeKind, w: &mut Window, cx: &mut Context<Self>) {
        self.pick_work_input(Intake::Office(kind), w, cx);
    }
    fn pick_work_media(
        &mut self,
        replace: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.work.fenced || self.work.has_unsaved() {
            return;
        }
        let Some((id, rev, doc)) = &self.work.selected else {
            return;
        };
        if let Some((key, hash)) = &replace {
            if self
                .work
                .media_sources
                .as_ref()
                .is_none_or(|m| !m.visible(key, hash, cx))
            {
                return;
            }
        }
        self.pick_work_input(Intake::Media{id:id.clone(),revision:*rev,title:doc.title.clone(),kind:doc.kind.clone(),replace,soundtrack:false},window,cx);
    }
    fn pick_work_input(&mut self,intake:Intake,window:&mut Window,cx:&mut Context<Self>){
        self.import_work_input(intake, None, window, cx);
    }
    fn drop_work_media(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.work.fenced || self.work.has_unsaved()
            || self.work.media_sources.as_ref().is_none_or(Sources::editing)
        { return; }
        if !(1..=WORK_MEDIA_SELECTION_LIMIT).contains(&paths.len()) {
            self.work.notice = Some(format!("Drop up to {WORK_MEDIA_SELECTION_LIMIT} local media files."));
            cx.notify();
            return;
        }
        let Some((id, revision, doc)) = &self.work.selected else { return; };
        let intake = Intake::Media { id: id.clone(), revision: *revision, title: doc.title.clone(),
            kind: doc.kind.clone(), replace: None, soundtrack: false };
        self.import_work_input(intake, Some(paths), window, cx);
    }
    fn import_work_input(&mut self,intake:Intake,dropped_paths:Option<Vec<std::path::PathBuf>>,window:&mut Window,cx:&mut Context<Self>){
        if self.busy()||self.work.fenced||(!matches!(intake,Intake::Source(_))&&self.work.has_unsaved())||!intake.is_current(&self.work){return;}
        let portable=matches!(intake,Intake::Project);
        let source=matches!(intake,Intake::Source(_));
        let subtitles=matches!(intake,Intake::Subtitles{..});
        let soundtrack=matches!(intake,Intake::Media{soundtrack:true,..});
        // Only normal imports receive the batch capability. Relinks,
        // soundtracks, packages, subtitles and Office remain single-file.
        let batch = matches!(intake, Intake::Media { replace: None, soundtrack: false, .. });
        let (mut runtime, modal) = if dropped_paths.is_some() {
            if !batch { return; }
            (None, None)
        } else {
            let hwnd = match window.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
                _ => return,
            };
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let Ok(mut runtime) = PlatformRuntime::new(hwnd, serial, format!("work-import-{serial}"))
            else {
                self.work.notice = Some("Windows file selection is unavailable.".into());
                cx.notify();
                return;
            };
            let request = if let Intake::Office(kind) = &intake {
                PlatformRequest::PickOpen {
                    purpose: FilePurpose::WorkImport,
                    filters: vec![FileFilter {
                        name: kind.label().into(),
                        extensions: vec![kind.extension().into()],
                    }],
                }
            } else { PlatformRequest::PickOpen {
                purpose: if source { FilePurpose::WorkSources } else if batch { FilePurpose::WorkMedia } else { FilePurpose::WorkImport },
                filters: vec![FileFilter {
                    name: if soundtrack{"WebM or MKV with Vorbis or Opus audio"}else if subtitles{"SRT or WebVTT subtitles"}else if source{"Work source files"}else if portable{"Portable Work project"}else{"Images, MP4, MOV, WebM, MKV, AAC, MP3, Ogg Vorbis or PCM audio"}.into(),
                    extensions: (if soundtrack{&["webm","mkv"][..]}else if subtitles{&["srt","vtt","txt"][..]}else if source{musebench_platform::services::WORK_SOURCE_EXTENSIONS}else if portable{&["musework"][..]}else{WORK_MEDIA_EXTENSIONS})
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                }],
            }};
            let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, window, cx, None) else {
                runtime.revoke();
                self.work.notice = Some("Windows file selection could not open.".into());
                cx.notify();
                return;
            };
            (Some(runtime), Some(modal))
        };
        let owner = self.work.owner.clone();
        let package = self.saved.inputs.work_package();
        let generation = self.work.generation;
        let movie_error = Arc::new(std::sync::Mutex::new(None::<String>));
        let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.work.media_active = Some(active.clone());
        self.work.busy = true;
        self.work.notice = Some(if soundtrack{"Choose a WebM or MKV movie with one mono or stereo track. Vorbis accepts up to 256 MiB and Opus up to 64 MiB."}else if subtitles{"Choose an SRT or WebVTT file up to 5 MiB."}else if source{"Choose CSV, JSON, Markdown, text, PNG, JPEG or static WebP files. Image copies include their embedded metadata."}else if portable{"Choose a portable Work project."}else{"Choose the local media file."}.into());
        if matches!(intake, Intake::Office(_)) {
            self.work.notice = Some("Choose one Office file up to 32 MiB to review before importing.".into());
        } else if let Some(paths) = &dropped_paths {
            self.work.notice = Some(format!("Checking {} dropped media file(s) before saving…", paths.len()));
        } else if batch {
            self.work.notice = Some(format!(
                "Select up to {WORK_MEDIA_SELECTION_LIMIT} files with Ctrl or Shift. The whole selection saves in one revision."
            ));
        }
        cx.notify();
        cx.spawn_in(window,async move|this,cx|{
            let current=|this:&WeakEntity<Self>,cx:&mut AsyncWindowContext|this.update(cx,|v,_|
                !v.closing && v.work.generation==generation && v.work.busy && !v.work.fenced
                    && (source || !v.work.has_unsaved()) && intake.is_current(&v.work)
            ).unwrap_or(false);
            let result=async{
                let (grants, mut files, retained_drop) = if let Some(paths) = dropped_paths {
                    let (files, retained) = cx.background_executor().spawn(async move {
                        let retained = paths.iter().map(|path| NativeDroppedFile::open(path, FilePurpose::WorkMedia))
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|_| WorkSaveError::Rejected)?;
                        let files = retained.iter().map(NativeDroppedFile::file).collect::<Result<Vec<_>, _>>()
                            .map_err(|_| WorkSaveError::Rejected)?;
                        Ok::<_, WorkSaveError>((files, retained))
                    }).await?;
                    if !current(&this,cx) { return Err(WorkSaveError::Rejected); }
                    (vec![], files, retained)
                } else {
                    let (Some(runtime), Some(modal)) = (runtime.as_mut(), modal) else { return Err(WorkSaveError::Rejected); };
                    let (valid,reply)=loop{let valid=current(&this,cx);if !valid{let _=runtime.set_document_epoch(2);}match modal.request.reply.poll(){Ok(None)=>cx.background_executor().timer(Duration::from_millis(40)).await,r=>break(valid,r)}};
                    let restored=this.update_in(cx,|_,w,cx|modal.finish(runtime,if valid{1}else{2},w,cx)).is_ok_and(|r|r.is_ok_and(|m|m.current));
                    if !valid||!restored||!current(&this,cx){return Err(WorkSaveError::Rejected);}
                    let grants = match reply {
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::WorkSourceGrants(grants)))) if source => grants,
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::WorkMediaGrants(grants))))
                            if batch && (1..=WORK_MEDIA_SELECTION_LIMIT).contains(&grants.len()) => grants,
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) if !source && !batch => vec![grant],
                        Ok(Some(PlatformOutcome::Cancelled)) => return Ok(None),
                        _ => return Err(WorkSaveError::Rejected),
                    };
                    if let Intake::Source(workspace) = &intake {
                        if grants.is_empty() || grants.len() > 8usize.saturating_sub(workspace.sources.len()) {
                            return Err(WorkSaveError::Compatibility);
                        }
                    }
                    let mut files = Vec::with_capacity(grants.len());
                    for grant in &grants {
                        if !current(&this,cx) || !grant.is_current() || grant.document_epoch() != 1 {
                            return Err(WorkSaveError::Rejected);
                        }
                        let pending = if source {
                            runtime.consume_work_source(grant.clone())
                        } else if batch {
                            runtime.consume_work_media(grant.clone())
                        } else {
                            runtime.consume_work_import(grant.clone())
                        }.map_err(|_| WorkSaveError::Rejected)?;
                        let file = loop {
                            // A consumed grant can outlive its destination.
                            // Stop polling and let the runtime revoke its work
                            // when the view or grant is no longer current.
                            if !current(&this,cx) || !grant.is_current() {
                                return Err(WorkSaveError::Rejected);
                            }
                            match pending.poll() {
                                Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                                Ok(Some(Ok(file))) => break file,
                                _ => return Err(WorkSaveError::Rejected),
                            }
                        };
                        files.push(file);
                    }
                    (grants, files, vec![])
                };
                if !current(&this,cx) || !grants.iter().all(|g| g.is_current()) {return Err(WorkSaveError::Rejected);}
                let chosen=intake.clone();
                let movie_error = movie_error.clone();
                if batch {
                    let count = files.len();
                    let _ = this.update(cx, |v, cx| {
                        v.work.notice = Some(format!("Checking {count} selected media file(s) before saving…"));
                        cx.notify();
                    });
                }
                cx.background_executor().spawn(async move{
                    // The original dropped paths remain pinned until review and save finish.
                    let _retained_drop = retained_drop;
                    let current=||grants.iter().all(|g| g.is_current())&&active.load(Ordering::Acquire);
                    let mut guard=owner.lock().map_err(|_|WorkSaveError::Rejected)?;
                    let library=guard.as_mut().ok_or(WorkSaveError::Rejected)?;
                    let probe=|b:&[u8],ext:&str|crate::work_document_export::probe_selected_media(b,ext,&current).map_err(|error|{
                        if matches!(ext, "mkv" | "webm") {
                            // Keep decoder diagnostics local. Do not present a raw
                            // container tag, file path or native exception as UI.
                            let detail = if error.contains("Windows") || error.contains("decoder") {
                                "Windows could not decode this movie. Check that the video and audio codecs are available."
                            } else if error.contains("Opus") || error.contains("Vorbis") || error.contains("soundtrack") {
                                "The movie’s audio track could not be read. Try a supported mono or stereo soundtrack."
                            } else {
                                "Choose a self-contained WebM or MKV with one supported video track and at most one audio track."
                            };
                            if let Ok(mut failure) = movie_error.lock() { *failure = Some(detail.into()); }
                        }
                        WorkSaveError::Compatibility
                    });
                    let mut media_count = None;
                    let (receipt,title,kind)=match chosen{
                        Intake::Office(kind) => {
                            let file = files.pop().ok_or(WorkSaveError::Rejected)?;
                            let draft = office::read(file, kind, &current).map_err(|message| {
                                if let Ok(mut reason) = movie_error.lock() { *reason = Some(message.into()); }
                                WorkSaveError::Compatibility
                            })?;
                            if !current() { return Err(WorkSaveError::Rejected); }
                            return Ok(Some(Imported::Office(Arc::new(draft))));
                        }
                        Intake::Subtitles{..}=>{
                            use std::io::Read;
                            let file=files.pop().ok_or(WorkSaveError::Rejected)?;
                            let limit=5*1024*1024;
                            let size=file.metadata().map_err(|_|WorkSaveError::Rejected)?.len();
                            if size>limit{return Err(WorkSaveError::Compatibility);}
                            let mut bytes=Vec::with_capacity(size as usize);
                            file.take(limit+1).read_to_end(&mut bytes).map_err(|_|WorkSaveError::Rejected)?;
                            if bytes.len() as u64!=size || !current(){return Err(WorkSaveError::Rejected);}
                            let text = decode_subtitle_text(&bytes).map_err(|message| {
                                if let Ok(mut reason) = movie_error.lock() { *reason = Some(message.into()); }
                                WorkSaveError::Compatibility
                            })?;
                            if !current() { return Err(WorkSaveError::Rejected); }
                            return Ok(Some(Imported::Subtitles(text)));
                        }
                        Intake::Source(workspace)=>return library.attach_legacy_sources(&package,&workspace,files,current).map(|s|Some(Imported::Source(s))),
                        Intake::Project=>library.import_portable_project(&package,files.pop().ok_or(WorkSaveError::Rejected)?,&current,probe)?,
                        Intake::Media{id,revision,title,kind,soundtrack:true,replace:None}=>{
                            let file = files.pop().ok_or(WorkSaveError::Rejected)?;
                            let receipt = library.import_movie_soundtrack(&package, &id, revision, file, &current,
                                |file, media| crate::work_document_export::extract_vorbis_soundtrack(file, media, &current)
                                    .map_err(|_| WorkSaveError::Compatibility))?;
                            (receipt, title, kind)
                        }
                        Intake::Media{soundtrack:true,..} => return Err(WorkSaveError::Rejected),
                        Intake::Media{id,revision,title,kind,replace,soundtrack:false}=>{
                            let target=replace.as_ref().map(|(id,h)|(id.as_str(),h.as_str()));
                            let probe_movie = |f: &std::fs::File, media: &str, len: u64|
                                crate::work_document_export::probe_selected_movie(f, media, len, &current)
                                    .map_err(|_| {
                                        if let Ok(mut failure) = movie_error.lock() {
                                            *failure = Some("Choose a self-contained H.264 MP4 or MOV up to 2 GiB and two hours, with optional mono or stereo AAC. Windows must be able to decode both tracks.".into());
                                        }
                                        WorkSaveError::Compatibility
                                    });
                            let receipt = if target.is_none() && batch {
                                let (receipt, count) = library.import_selected_media_batch(
                                    &package, &id, revision, files, &current, probe, probe_movie,
                                )?;
                                media_count = Some(count);
                                receipt
                            } else {
                                if files.len() != 1 || target.is_none() || batch {
                                    return Err(WorkSaveError::Rejected);
                                }
                                let file = files.pop().ok_or(WorkSaveError::Rejected)?;
                                if kind == "video" {
                                    library.import_selected_video_media(&package, &id, revision, file, target, &current, probe, probe_movie)?
                                } else {
                                    library.import_selected_media(&package, &id, revision, file, target, &current, probe)?
                                }
                            };
                            (receipt, title, kind)
                        }
                    };
                    let doc=library.open_written(&receipt,&title,&kind).map_err(|_|WorkSaveError::Unknown)?;
                    Ok(Some(Imported::Document(receipt,doc,media_count)))
                }).await
            }.await;
            if let Some(runtime) = runtime.as_mut() {
                runtime.revoke();while matches!(runtime.poll_closed(),Ok(false)){cx.background_executor().timer(Duration::from_millis(30)).await;}
            }
            let _=this.update_in(cx,|v,w,cx|{if v.work.generation==generation{
                v.work.media_active=None;v.work.busy=false;
                v.work.notice=Some(match result{
                    Ok(Some(Imported::Office(draft))) if intake.is_current(&v.work) => {
                        v.work.review_office(draft, w, cx);
                        "Review the editable copy before importing it into Work.".into()
                    }
                    Ok(Some(Imported::Office(_))) => "The Work destination changed. Select the file again.".into(),
                    Ok(Some(Imported::Subtitles(text))) if intake.is_current(&v.work)=>{v.work.review_subtitle_file(text,w,cx);"Review the subtitles and save to replace the current captions.".into()},
                    Ok(Some(Imported::Subtitles(_)))=>"The selected video changed.".into(),
                    Err(WorkSaveError::Compatibility) if subtitles => movie_error.lock().ok().and_then(|mut slot| slot.take())
                        .unwrap_or_else(|| "Choose an SRT or WebVTT file up to 5 MiB encoded as UTF-8 or BOM-marked UTF-16.".into()),
                    Err(WorkSaveError::Compatibility) if soundtrack=>"Use one continuous mono or stereo track with known duration. Vorbis accepts movies up to 256 MiB. 48 kHz Opus requires a supported video track, a Windows decoder and a movie up to 64 MiB. The WAV must fit 64 MiB.".into(),
                    Ok(Some(Imported::Source(workspace)))=>{if let Some(panel)=&mut v.work.sources{panel.accept_attachment(workspace);} "Sources updated.".into()},
                    Ok(Some(Imported::Document(receipt,doc,count)))=>{
                        v.work.selected=Some((receipt.item_id,receipt.revision,doc));
                        v.work.media_sources=None;
                        v.work.objects=None;
                        if portable { format!("Project imported with {} saved version(s).", receipt.revision+1) }
                        else if soundtrack { format!("WAV soundtrack saved in revision {}. Select the new asset on the timeline to insert it.", receipt.revision) }
                        else if let Some(summary) = count {
                            let mut notice=format!("Saved {} media {} in revision {}.",summary.distinct,
                                if summary.distinct==1 {"file"} else {"files"},receipt.revision);
                            if summary.duplicates>0 {
                                notice.push_str(&format!(" Skipped {} duplicate selections.",summary.duplicates));
                            }
                            if !summary.skipped.is_empty(){
                                let numbers=summary.skipped.iter().map(|n|format!("#{n}")).collect::<Vec<_>>().join(", ");
                                notice.push_str(&format!(" Unsupported format or size for {numbers}."));
                            }
                            notice
                        }
                        else { format!("Media saved in revision {}.", receipt.revision) }
                    },
                    Ok(None)=>"File selection cancelled.".into(),
                    Err(WorkSaveError::Compatibility) if source=>"Choose up to eight sources per item. Each must be a supported PNG, JPEG, static WebP or UTF-8 CSV, JSON, Markdown or text file up to 2 MiB.".into(),
                    Err(WorkSaveError::Compatibility) => movie_error.lock().ok().and_then(|mut slot| slot.take())
                        .unwrap_or_else(|| if portable {
                            "This project contains a format or amount of media the native importer cannot open.".into()
                        } else if batch {
                            "Check the selected media formats and sizes. Select up to 32 files and 4 GiB total, including up to 100 MiB of images. Each image can be up to 25 MiB. Video projects support H.264 MP4 or MOV up to 2 GiB. Other media files must fit 64 MiB.".into()
                        } else {
                            "Choose PNG, JPEG or WebP up to 25 MiB. Video projects accept H.264 MP4 or MOV up to 2 GiB. WebM, MKV, AAC, MP3, Ogg Vorbis and PCM WAVE accept up to 64 MiB. Video requires a compatible Windows decoder.".into()
                        }),
                    Err(WorkSaveError::Paste(_))=>"Layer paste is unavailable for this operation. Reopen the project and try again.".into(),
                    Err(WorkSaveError::Rejected)=>"The saved revision or selected file could not be verified. Reopen the item to review it.".into(),
                    Err(WorkSaveError::Unknown)=>{v.work.fenced=true;"The save is unconfirmed. Reopen the workspace to review the library.".into()}
                });cx.notify();}});
        }).detach();
    }
}
