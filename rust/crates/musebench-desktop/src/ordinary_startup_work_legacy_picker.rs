use super::*;
use gpui_kit::component::ActiveTheme;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use musebench_platform::{
    ordinary_profile::{WorkAssetRow, WorkSaveError},
    services::{FileFilter, FilePurpose, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

use musebench_core::work::document_print::source::Format as Office;
use std::{fs::File,path::PathBuf};
use musebench_core::work::artboard_settings::Options;
use musebench_core::work::saved_library::jobs::HistoricalExport;
// Export workers must not wait indefinitely for a busy library owner. The
// caller retains the owner and rechecks the destination while saving.
fn export_owner_slot<T>(
    owner: &std::sync::Mutex<T>,
    deadline: std::time::Instant,
    current: impl Fn() -> bool,
) -> Result<std::sync::MutexGuard<'_, T>, &'static str> {
    loop {
        if !current() {
            return Err("Work export cancelled.");
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err("The Work library is busy. Try exporting again.");
        }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err("Work library unavailable."),
            Err(std::sync::TryLockError::WouldBlock) =>
                std::thread::sleep(remaining.min(Duration::from_millis(20))),
        }
    }
}

#[cfg(test)]
mod export_owner_tests {
    use super::export_owner_slot;
    use std::{sync::Mutex, time::{Duration, Instant}};

    #[::core::prelude::v1::test]
    fn export_owner_wait_obeys_deadline_and_cancellation() {
        let owner = Mutex::new(1);
        let guard = owner.lock().unwrap();
        assert!(export_owner_slot(&owner, Instant::now(), || true).is_err());
        assert!(export_owner_slot(&owner, Instant::now() + Duration::from_secs(1), || false).is_err());
        assert!(export_owner_slot(&owner, Instant::now() + Duration::from_millis(5), || true).is_err());
        drop(guard);
        assert_eq!(*export_owner_slot(&owner, Instant::now() + Duration::from_secs(1), || true).unwrap(), 1);
    }
}

// Limit the suggested Windows filename without splitting a UTF-16 surrogate pair.
fn export_project_stem(title: &str) -> String {
    let mut units = 0;
    title.chars().map(|c| if c <= '\u{1f}' || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take_while(|c| {
            units += c.len_utf16();
            units <= 100
        }).collect()
}

#[cfg(test)]
mod filename_tests {
    use super::export_project_stem;

    #[::core::prelude::v1::test]
    fn export_stem_never_splits_supplementary_characters() {
        assert_eq!(export_project_stem(&format!("{}🧭", "a".repeat(99))), "a".repeat(99));
        assert_eq!(export_project_stem(&format!("{}🧭", "a".repeat(98))), format!("{}🧭", "a".repeat(98)));
        assert_eq!(export_project_stem("a/b:c"), "a_b_c");
    }
}

#[derive(Clone)]
enum Chosen {
    EditableHiddenSlides { id: String, revision: u64, range: String },
    OriginalOffice { id: String, revision: u64, row: WorkAssetRow, token: Arc<()>, extension: &'static str },
    Captions { id:String, revision:u64, extension:&'static str },
    Output { id:String, catalog:[u8;32], format:Office, token:std::sync::Weak<()> },
    Rendered{id:String,digest:[u8;32],format:musebench_core::work::legacy_output::Format,dark:bool},
    Package {id:String,revision:u64,history:bool},
    Legacy {id:String,digest:[u8;32],format:Format},
    Document {id:String,revision:u64,format:Office,range:String,options:Options},
    Historical { source: Arc<HistoricalExport>, active: Arc<AtomicBool> },
}
impl Chosen {
    fn name(&self)->&'static str{match self{
        Self::EditableHiddenSlides { .. } => "PowerPoint including hidden objects",
        Self::OriginalOffice{..}=>"original Office file",Self::Captions{extension,..}=>if *extension=="vtt"{"WebVTT captions"}else{"SRT captions"},Self::Rendered{format,..}=>format.name(),Self::Package{..}=>"Muse Work project",Self::Legacy{format,..}=>format.name(),Self::Output{format,..}|Self::Document{format,..}=>format.name(),Self::Historical{source,..}=>source.format.name()}}
    fn extension(&self)->&'static str{match self{
        Self::EditableHiddenSlides { .. } => "pptx",
        Self::OriginalOffice{extension,..}|Self::Captions{extension,..}=>extension,Self::Rendered{format,..}=>format.extension(),Self::Package{..}=>"musework",Self::Legacy{format,..}=>format.extension(),Self::Output{format,..}|Self::Document{format,..}=>format.extension(),Self::Historical{source,..}=>source.format.extension()}}
    fn current(&self,work:&WorkBrowse)->bool{match self{
        Self::OriginalOffice{id,revision,row,token,extension} => !work.has_unsaved()
            && work.selected.as_ref().is_some_and(|(item,head,_)| item==id && head==revision)
            && row.original_office_extension()==Some(*extension)
            && work.media_sources.as_ref().is_some_and(|source| source.original_office_current(row,token)),
        Self::Captions{id,revision,..}=> !work.has_unsaved() && work.selected.as_ref()
            .is_some_and(|(i,r,doc)| i==id && r==revision && doc.kind=="video" && doc.has_captions),
        Self::Output{id,catalog,format,token}=>work.output_is_current(id,*catalog,*format,token),
        Self::Rendered{id,digest,..}=>work.legacy.as_ref().is_some_and(|p|&p.id==id&&&p.digest==digest),
        Self::Package{id,revision,..}=>work.selected.as_ref().is_some_and(|(i,r,_)|i==id&&r==revision),
        Self::Legacy{id,digest,format}=>work.legacy.as_ref().is_some_and(|p|&p.id==id&&&p.digest==digest&&&p.format==format),
        Self::EditableHiddenSlides { id, revision, .. } => !work.has_unsaved()
            && work.selected.as_ref().is_some_and(|(item, head, doc)|
                item == id && head == revision && Office::Pptx.supports(&doc.kind)),
        Self::Document{id,revision,format,..}=>work.selected.as_ref().is_some_and(|(i,r,d)|i==id&&r==revision&&format.supports(&d.kind)),
        Self::Historical { source, active } => active.load(Ordering::Acquire) && work.historical_is_current(source),
    }}
    fn save(&self,owner:&OrdinaryWorkLibrary,package:&WorkPackage,file:Option<&mut File>,current:impl Fn()->bool+Sync)->Result<(Option<PathBuf>,usize,String),String>{
        let mut detail=None;
        let mut warnings=String::new();
        let outcome=match self{
            Self::EditableHiddenSlides { id, revision, range } => {
                let destination = file.ok_or("Choose a new file for the editable copy.")?;
                owner.export_hidden_slides(id, *revision, range, destination, || current(), |saved| {
                        let notes = crate::work_pptx::warnings_with_hidden(saved, range)
                            .map_err(|_| WorkSaveError::Rejected)?;
                        warnings = format!(" {}", notes.join(" "));
                        crate::work_pptx::render_with_hidden(saved, range).map_err(|e| {
                            detail = Some(e.to_owned());
                            WorkSaveError::Compatibility
                        })
                    })
            }
            Self::OriginalOffice{id,revision,row,..} => {
                let destination=file.ok_or("Choose a new file for the original Office document.")?;
                owner.save_original_office_asset(id,*revision,row,destination,&current).map(|n|(None,n))
            }
            Self::Captions{id,revision,extension} => {
                let destination=file.ok_or("Choose a new subtitle file.")?;
                owner.save_subtitle_copy(id,*revision,extension,destination,&current).map(|(n,notes)|{
                    for note in notes { warnings.push(' '); warnings.push_str(&note); }
                    (None,n)
                })
            }
            Self::Output{id,catalog,format,token} => {
                let destination = file.ok_or("Choose a new file for the verified output.")?;
                owner.copy_saved_output(id,*catalog,*format,destination,||token.upgrade().is_some() && current())
            }
            Self::Historical { source, active } => {
                let destination = file.ok_or("Choose a new destination for the saved revision.")?;
                let live = || active.load(Ordering::Acquire) && current();
                owner.export_historical_job(package, source, destination, &live, |saved, movies| {
                    if source.format == Office::Pptx {
                        let notes = crate::work_pptx::warnings(saved, &source.range)
                            .map_err(|_| WorkSaveError::Rejected)?;
                        if !notes.is_empty() { warnings = format!(" {}", notes.join(" ")); }
                    }
                    let rendered = if source.format == Office::VideoMp4 {
                        crate::work_document_export::render_movies(saved, movies, &source.options, &live)
                    } else {
                        crate::work_document_export::render_current(
                            saved, source.format, &source.range, &source.options, &live,
                        )
                    };
                    rendered.map_err(|e| { detail = Some(e); WorkSaveError::Compatibility })
                })
            }
            Self::Rendered{id,digest,format,dark}=>owner.export_legacy_rendered(package,id,*digest,*format,*dark,file.ok_or("The selected file is unavailable.")?,&current,|job|crate::work_document_export::legacy::render(job,&current).map_err(|e|{detail=Some(e);WorkSaveError::Compatibility})).map(|n|(None,n)),
            Self::Package{id,revision,history}=>owner.export_portable_project(package,id,*revision,*history,file.ok_or("The selected project file is unavailable.")?,current).map(|n|(None,n)),
            Self::Legacy{id,digest,format}=>owner.export_legacy_selected(id,*digest,*format,package,file.ok_or("The selected file is unavailable.")?,current).map(|size|(None,size)),
            Self::Document{id,revision,format:Office::VideoMp4,range,options} =>
                owner.export_with_movies(package, id, *revision, Office::VideoMp4, options, range,
                    file, &current, true, |saved, movies| {
                        crate::work_document_export::render_movies(saved, movies, options, &current)
                            .map_err(|e| { detail = Some(e); WorkSaveError::Compatibility })
                    }),
            Self::Document{id,revision,format,range,options}=>owner.export_with_settings(package,id,*revision,*format,options,range,file,&current,|saved|{
                if *format==Office::Pptx{warnings=format!(" {}",crate::work_pptx::warnings(saved,range).map_err(|_|WorkSaveError::Rejected)?.join(" "));}
                crate::work_document_export::render_current(saved,*format,range,options,&current).map_err(|e|{detail=Some(e);WorkSaveError::Compatibility})
            })
        };
        outcome.map(|(path,bytes)|(path,bytes,warnings)).map_err(|err|detail.unwrap_or_else(||match err{
            WorkSaveError::Unknown=>"Check the selected file before exporting again. Its final contents could not be confirmed.",
            WorkSaveError::Compatibility=>"The saved document contains a format this export cannot preserve.",
            _=>"The export could not be completed. Reopen the item and check the destination before trying again.",
        }.into()))
    }
}
impl OrdinaryStartupView {
    pub(in super::super) fn save_original_office(&mut self, id:String, revision:u64,
        row:WorkAssetRow, token:Arc<()>, window:&mut Window, cx:&mut Context<Self>) {
        if self.closing || self.opening || self.busy() || self.work.busy || self.work.fenced
            || !matches!(self.section, crate::ordinary_startup_view::Section::Work) { return; }
        let Some(extension)=row.original_office_extension() else { return; };
        let target=Chosen::OriginalOffice{id,revision,row,token,extension};
        if target.current(&self.work) { self.pick_work_export(target,window,cx); }
    }
    pub(in super::super) fn pick_caption_copy(
        &mut self, extension:&'static str, window:&mut Window, cx:&mut Context<Self>,
    ) {
        if self.closing || self.busy() || self.work.busy || self.work.fenced
            || !matches!(extension,"srt"|"vtt")
            || !matches!(self.section,crate::ordinary_startup_view::Section::Work) {return}
        let Some((id,revision,_))=&self.work.selected else{return};
        let target=Chosen::Captions{id:id.clone(),revision:*revision,extension};
        if target.current(&self.work) {self.pick_work_export(target,window,cx);}
    }

    pub(in super::super) fn save_verified_output(
        &mut self, id:String, catalog:[u8;32], format:Office, token:std::sync::Weak<()>,
        window:&mut Window, cx:&mut Context<Self>,
    ) {
        if self.closing || self.busy() || self.work.busy || self.work.fenced || self.work.has_unsaved()
            || !matches!(self.section, crate::ordinary_startup_view::Section::Work)
            || !self.work.output_is_current(&id,catalog,format,&token) { return; }
        self.pick_work_export(Chosen::Output{id,catalog,format,token},window,cx);
    }

    pub(in super::super) fn save_historical_job(
        &mut self, source: Arc<HistoricalExport>, active: Arc<AtomicBool>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.closing || self.busy() || !matches!(self.section, crate::ordinary_startup_view::Section::Work)
            || !self.work.historical_is_current(&source) || !active.load(Ordering::Acquire) { return; }
        self.pick_work_export(Chosen::Historical { source, active }, window, cx);
    }

    pub(super) fn save_rendered_legacy(&mut self,format:musebench_core::work::legacy_output::Format,window:&mut Window,cx:&mut Context<Self>){
        let Some(preview)=&self.work.legacy else{return;};
        if self.busy()||self.work.fenced{return;}
        let target=Chosen::Rendered{id:preview.id.clone(),digest:preview.digest,format,dark:cx.theme().is_dark()};
        self.pick_work_export(target,window,cx);
    }
    pub(super) fn save_selected_work_export(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.work.fenced {
            return;
        }
        let Some(preview) = self.work.legacy.as_ref() else {
            return;
        };
        let target=Chosen::Legacy{id:preview.id.clone(),digest:preview.digest,format:preview.format};
        self.pick_work_export(target,window,cx);
    }
    pub(in super::super) fn save_portable_work(&mut self,history:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.busy()||self.work.fenced||self.work.has_unsaved(){return;}
        let Some((id,revision,_))=&self.work.selected else{return;};
        self.pick_work_export(Chosen::Package{id:id.clone(),revision:*revision,history},window,cx);
    }
    // Never persist this consent or reuse it for workspace/history exports.
    pub(in super::super) fn save_hidden_slides(
        &mut self, expected: &(String, u64), window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || self.work.fenced || self.work.has_unsaved() { return; }
        let Some(input) = &self.work.export_range else { return };
        if input.update(cx, |i,cx| i.marked_text_range(window,cx).is_some()) { return; }
        let target = Chosen::EditableHiddenSlides {
            id: expected.0.clone(),
            revision: expected.1,
            range: input.read(cx).value().to_string(),
        };
        if target.current(&self.work) {
            self.pick_work_export(target, window, cx);
        }
    }

    pub(in super::super) fn export_structured_work(&mut self,format:Office,selected:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.busy()||self.work.fenced||self.work.has_unsaved(){return;}
        let Some((id,rev,doc))=&self.work.selected else{return};
        if !format.supports(&doc.kind){return;}
        let Some(range)=&self.work.export_range else{return};
        if range.update(cx,|i,cx|i.marked_text_range(window,cx).is_some()){return;}
        let options=if matches!(format,Office::MotionGif|Office::MotionMp4|Office::VideoMp4) {
            let Some(form)=&self.work.motion_export else{return};
            match form.options(window,cx){Ok(o)=>o,Err(e)=>{self.work.notice=Some(e.into());cx.notify();return;}}
        }else if format.artboard() || format==Office::SlidePdf {
            let Some(fields)=&self.work.artboard_form else{return};
            match fields.read(format==Office::ArtboardPdf,format==Office::ArtboardJpeg,matches!(format,Office::ArtboardJpeg|Office::ArtboardWebp),window,cx){Ok(o)=>o,Err(e)=>{self.work.notice=Some(e.into());cx.notify();return;}}
        }else{Options::default()};
        let range=if matches!(format,Office::Pptx|Office::SlidePdf|Office::Pdf|Office::ArtboardPdf){range.read(cx).value().to_string()}else{String::new()};
        let target=Chosen::Document{id:id.clone(),revision:*rev,format,range,options};
        if selected {self.pick_work_export(target,window,cx);return;}
        let active=self.work.motion_export_token(matches!(format,Office::MotionGif|Office::MotionMp4|Office::VideoMp4));
        let owner=self.work.owner.clone();let package=self.saved.inputs.work_package();let generation=self.work.generation;
        self.work.busy=true;self.work.notice=Some(format!("Exporting {}…",target.name()));cx.notify();
        let job=cx.background_executor().spawn(async move {
            let lock=export_owner_slot(&owner,std::time::Instant::now()+Duration::from_secs(8),||active.as_ref().is_none_or(|a|a.load(Ordering::Acquire)))?;
            target.save(lock.as_ref().ok_or("Work library closed.")?,&package,None,||active.as_ref().is_none_or(|a|a.load(Ordering::Acquire)))
        });
        cx.spawn(async move|this,cx|{let result=job.await;let _=this.update(cx,|this,cx|{
            if this.work.generation==generation {
                this.work.active_motion=None;
                this.work.busy=false;
                this.work.notice=Some(match result {Ok((Some(path),n,warnings))=>format!("Saved {n} bytes to {}.{warnings}",musebench_platform::process::normal_path(&path)),Ok(_)=>"Export saved.".into(),Err(message)=>message});
                cx.notify();
            }
        });}).detach();
    }
    fn pick_work_export(&mut self,target:Chosen,window:&mut Window,cx:&mut Context<Self>){
        let label=target.name();
        let extension=target.extension();
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => return,
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(hwnd, serial, format!("work-export-{serial}"))
        else {
            self.work.notice = Some("The Windows Save dialog is unavailable.".into());
            cx.notify();
            return;
        };
        let project_name=self.work.selected.as_ref().map(|(_,_,d)| export_project_stem(&d.title))
            .filter(|s|!s.is_empty()).unwrap_or_else(||"Work project".into());
        let historical = matches!(&target, Chosen::Historical { .. } | Chosen::Output { .. } | Chosen::Captions { .. } | Chosen::OriginalOffice { .. });
        let purpose = if historical { FilePurpose::WorkRecoveryExport } else { FilePurpose::WorkExport };
        let stem = match &target {
            Chosen::EditableHiddenSlides { .. } => "MuseBench-slides-including-hidden".into(),
            Chosen::OriginalOffice { .. } => "MuseBench-original-office".into(),
            Chosen::Captions { .. } => "MuseBench-captions".into(),
            Chosen::Output { .. } => "MuseBench-output".into(),
            Chosen::Historical { source, .. } => format!("MuseBench-revision-{}", source.revision),
            Chosen::Package { .. } => project_name,
            Chosen::Document { format: Office::Pptx | Office::SlidePdf, .. } => "MuseBench-slides".into(),
            Chosen::Document { format: Office::MotionGif | Office::MotionMp4, .. } => "MuseBench-motion".into(),
            Chosen::Document { format: Office::VideoMp4, .. } => "MuseBench-video".into(),
            Chosen::Document { format, .. } if format.artboard() => "MuseBench-artboard".into(),
            Chosen::Document { .. } => "MuseBench-document".into(),
            Chosen::Legacy { .. } | Chosen::Rendered { .. } => "MuseBench-artifact".into(),
        };
        let request = PlatformRequest::PickSave {
            purpose,
            suggested_name: format!("{stem}.{extension}"),
            filters: vec![FileFilter {
                name: label.into(),
                extensions: vec![extension.into()],
            }],
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, window, cx, None) else {
            runtime.revoke();
            self.work.notice = Some("The Windows Save dialog could not open.".into());
            cx.notify();
            return;
        };
        let generation = self.work.generation;
        let package = self.saved.inputs.work_package();
        let owner = self.work.owner.clone();
        let active=self.work.motion_export_token(matches!(&target,Chosen::Document{format:Office::MotionGif|Office::MotionMp4|Office::VideoMp4,..}|Chosen::Rendered{format:musebench_core::work::legacy_output::Format::Mp4,..}));
        self.work.busy = true;
        self.work.notice = Some(if matches!(&target, Chosen::EditableHiddenSlides { .. }) {
            "Choose a new file. Recipients can reveal all hidden objects in the selected slides."
        } else if matches!(&target,Chosen::OriginalOffice{..}) {
            "Choose a new file for the retained Office original. Its exact saved bytes will be checked; no document will be regenerated or replaced."
        } else if matches!(&target,Chosen::Output{..}) {
            "Choose a new file for the copy. MuseBench will check the receipt again before saving."
        } else if matches!(&target,Chosen::Captions{..}) {
            "Choose a new subtitle file. The export includes saved caption text and timing."
        } else if historical {
            "Choose a new file for the saved revision. Existing files cannot be replaced."
        } else { "Choose where to save the export." }.into());
        cx.notify();
        cx.spawn_in(window,async move |this,cx|{
            let current=|this:&WeakEntity<Self>,cx:&mut AsyncWindowContext|this.update(cx,|v,_|
                !v.closing && v.work.generation==generation && v.work.busy && !v.work.fenced &&
                (!historical || matches!(v.section, crate::ordinary_startup_view::Section::Work)) &&
                target.current(&v.work)).unwrap_or(false);
            let (valid,reply)=loop{
                let valid=current(&this,cx);
                if !valid{let _=runtime.set_document_epoch(2);}
                match modal.request.reply.poll(){
                    Ok(None)=>cx.background_executor().timer(Duration::from_millis(40)).await,
                    reply=>break(valid,reply)
                }
            };
            let restored=this.update_in(cx,|_,w,cx|modal.finish(&mut runtime,if valid{1}else{2},w,cx)).is_ok_and(|r|r.is_ok_and(|m|m.current));
            let result:Result<(usize,String),String>=async{
                if !valid||!restored||!current(&this,cx){return Err("The selected Work item changed.".into());}
                let grant = match reply {
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                        if grant.purpose() == purpose && grant.is_current()
                            && grant.document_epoch() == 1 => grant,
                    Ok(Some(PlatformOutcome::Cancelled)) => return Err("Work export cancelled.".into()),
                    Ok(Some(PlatformOutcome::Denied)) if historical =>
                        return Err(format!("Choose a new .{extension} file in a writable local folder. Existing files cannot be replaced.")),
                    Ok(Some(PlatformOutcome::Denied)) =>
                        return Err(format!("Choose a writable .{extension} file in a local folder.")),
                    _ => return Err("The Windows Save dialog could not confirm the destination.".into()),
                };
                let pending = if historical {
                    runtime.consume_work_recovery_export(grant.clone())
                } else {
                    runtime.consume_work_export(grant.clone())
                }.map_err(|_|"The selected file is unavailable.")?;
                let mut file=loop{
                    match pending.poll(){
                        Ok(None)=>cx.background_executor().timer(Duration::from_millis(30)).await,
                        Ok(Some(Ok(file)))=>break file,
                        _=>return Err("The selected file is unavailable.".into())
                    }
                };
                if !current(&this,cx)||!grant.is_current(){return Err("The selected Work item or destination changed. Check the chosen destination; an empty file may remain.".into());}
                if let Chosen::Historical { source, .. } = &target {
                    let _ = this.update(cx, |v, cx| {
                        if v.work.historical_is_current(source) {
                            v.work.notice = Some(format!("Exporting revision {} as {label}…", source.revision));
                            cx.notify();
                        }
                    });
                }
                let target=target.clone();
                cx.background_executor().spawn(async move{
                    let g=export_owner_slot(&owner,std::time::Instant::now()+Duration::from_secs(8),
                        ||grant.is_current()&&active.as_ref().is_none_or(|a|a.load(Ordering::Acquire)))
                        .map_err(|message|format!("{message} Check the chosen destination; an empty file may remain."))?;
                    target.save(g.as_ref().ok_or("Work library closed. Check the chosen destination; an empty file may remain.")?,&package,Some(&mut file),||grant.is_current()&&active.as_ref().is_none_or(|a|a.load(Ordering::Acquire)))
                        .map(|(_,n,warnings)|(n,warnings))
                        .map_err(|message|format!("{message} Check the chosen destination; an empty file may remain."))
                }).await
            }.await;
            runtime.revoke();
            while matches!(runtime.poll_closed(),Ok(false)){cx.background_executor().timer(Duration::from_millis(35)).await;}
            let _=this.update(cx,|v,cx|{
                if v.work.generation==generation{
                    v.work.active_motion=None;
                    v.work.busy=false;
                    let earlier = if let Chosen::Historical { source, active } = &target {
                        let canceled = !active.load(Ordering::Acquire);
                        v.work.finish_historical_export(source);
                        Some((source.revision, canceled))
                    } else { None };
                    v.work.notice = Some(match (result, earlier) {
                        (Ok((n, warnings)), Some((revision, _))) => format!("Saved revision {revision} as {label} · {n} bytes.{warnings}"),
                        (Ok((n, warnings)), None) => format!("Saved {n} bytes as {label}.{warnings}"),
                        (Err(_), Some((_, true))) => "Cancellation requested. Check the chosen destination before trying again.".into(),
                        (Err(message), _) => message,
                    });
                    cx.notify();
                }
            });
        }).detach();
    }
}
