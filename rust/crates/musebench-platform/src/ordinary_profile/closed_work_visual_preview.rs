use super::*;
use musebench_core::work::artboard_settings::{Boards, Options};
use musebench_core::work::creative_edit::controls::layout::{LayerClipboard, LayerTransfer};
use musebench_core::work::document_print::source::{Format, Saved};

impl OrdinaryWorkLibrary {
    /// Admit a layer transfer from the current saved artboard. Clipboard
    /// fragments retain only references to managed assets in this project.
    pub fn prepare_canvas_layers(
        &self,
        id: &str,
        revision: u64,
        surface: &str,
        selection: &[String],
        transfer: LayerTransfer,
        clipboard: Option<&LayerClipboard>,
    ) -> Result<LayerClipboard, WorkSaveError> {
        use WorkSaveError::Rejected;
        let boards = self.viewed.as_ref()
            .filter(|view| view.id == id && view.revision == revision)
            .and_then(|view| view.controls.boards.as_ref())
            .filter(|boards| boards.active == surface)
            .ok_or(Rejected)?;
        let mut options = Options::default();
        options.boards = Boards::One(surface.into());
        self.with_saved_content(
            id, revision, Format::ArtboardPng, &options, "", true, &|| true,
            |saved| {
                let fragment = if transfer == LayerTransfer::Paste {
                    let fragment = clipboard.filter(|clip| clip.matches_document(&saved.document)
                        && clip.fits(boards)).ok_or(Rejected)?;
                    // Pasting onto another artboard may reference assets absent
                    // from this board's own preview. Verify those references too.
                    let missing = fragment.asset_ids()
                        .filter(|asset| !saved.assets.contains_key(*asset))
                        .collect();
                    self.held_scene_media(id, &saved.document, missing, Format::ArtboardPng, true, &|| true)?;
                    fragment.clone()
                } else {
                    LayerClipboard::capture(&saved.document, surface, selection, transfer == LayerTransfer::Cut)
                        .ok_or(Rejected)?
                };
                self.roots.revalidate()?;
                Ok(fragment)
            },
        )
    }

    /// Copy the selected movie while the original snapshot, catalog and bytes are held.
    /// The caller must release the library lock before decoding the private copy.
    pub fn prepare_clip_proxy<T>(
        &self, id: &str, revision: u64, clip_id: &str,
        current: impl Fn() -> bool,
        prepare: impl FnOnce(&Saved) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.prepare_clip_proxy_files(id, revision, clip_id, current, false,
            |saved, _| prepare(saved))
    }
    pub fn prepare_clip_proxy_files<T>(
        &self, id: &str, revision: u64, clip_id: &str,
        current: impl Fn() -> bool, stream: bool,
        prepare: impl FnOnce(&Saved, &media::MovieFiles) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.viewed.as_ref()
            .filter(|v| v.id == id && v.revision == revision && v.controls.motion_clock.is_none())
            .and_then(|v| v.controls.timeline.as_ref())
            .and_then(|timeline| timeline.clip(clip_id))
            .filter(|clip| clip.kind == "video")
            .ok_or(WorkSaveError::Rejected)?;
        self.with_movie_content(
            id, revision, Format::VideoMp4, &Options::default(), &format!("proxy:{clip_id}"),
            true, &current, stream, |saved, files| {
                let result = prepare(saved, files)?;
                if !current() { return Err(WorkSaveError::Rejected); }
                self.roots.revalidate()?;
                Ok(result)
            },
        )
    }

    /// Prepare owned audio while the original source, revision and media are held. Playback must
    /// use only the returned immutable data and a same-view cancellation token, never the library lock.
    pub fn prepare_video_preview_audio<T>(&self,id:&str,revision:u64,start_tick:u64,current:impl Fn()->bool,prepare:impl FnOnce(&Saved,u64,u64)->Result<T,WorkSaveError>)->Result<T,WorkSaveError>{
        let view=self.viewed.as_ref().filter(|v|v.id==id&&v.revision==revision&&v.controls.motion_clock.is_none()&&v.controls.timeline.is_some()).ok_or(WorkSaveError::Rejected)?;
        let end=view.controls.video_extent_ticks();
        self.prepare_video_preview_audio_range(id, revision, start_tick, end, current, prepare)
    }

    /// Use the same saved half-open interval as the picture worker. A range
    /// preview must not load or play unrelated audio later in the timeline.
    pub fn prepare_video_preview_audio_range<T>(
        &self, id: &str, revision: u64, start_tick: u64, end: u64,
        current: impl Fn() -> bool,
        prepare: impl FnOnce(&Saved, u64, u64) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.video_range(id, revision, start_tick, end, true, false, current,
            |saved, _, from, to| prepare(saved, from, to))
    }

    /// Validate and copy the visual sources while their manifest, revision and assets are held.
    /// The returned session may only use those copied bytes, with the caller's current-view token.
    pub fn prepare_video_playback<T>(&self,id:&str,revision:u64,start_tick:u64,current:impl Fn()->bool,prepare:impl FnOnce(&Saved,u64,u64)->Result<T,WorkSaveError>)->Result<T,WorkSaveError>{
        let view=self.viewed.as_ref().filter(|v|v.id==id&&v.revision==revision&&v.controls.motion_clock.is_none()&&v.controls.timeline.is_some()).ok_or(WorkSaveError::Rejected)?;
        let end=view.controls.video_extent_ticks();
        self.prepare_video_playback_range(id, revision, start_tick, end, current, prepare)
    }

    /// A short preview can cross cuts and tracks without loading assets from
    /// the rest of the project. The range is half-open in saved timeline ticks.
    pub fn prepare_video_playback_range<T>(
        &self, id: &str, revision: u64, start_tick: u64, end: u64,
        current: impl Fn() -> bool,
        prepare: impl FnOnce(&Saved, u64, u64) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.video_range(id, revision, start_tick, end, false, false, current,
            |saved, _, from, to| prepare(saved, from, to))
    }
    /// Only accept movie handles from the reviewed saved range. Each reader
    /// owns its own cursor, including after the library lock is released.
    pub fn prepare_video_range_files<T>(
        &self, id: &str, revision: u64, start_tick: u64, end: u64, audio: bool,
        current: impl Fn() -> bool,
        prepare: impl FnOnce(&Saved, &media::MovieFiles, u64, u64) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.video_range(id, revision, start_tick, end, audio, true, current, prepare)
    }
    fn video_range<T>(
        &self, id: &str, revision: u64, start_tick: u64, end: u64, audio: bool,
        stream: bool, current: impl Fn() -> bool,
        prepare: impl FnOnce(&Saved, &media::MovieFiles, u64, u64) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        let view = self.viewed.as_ref()
            .filter(|v| v.id == id && v.revision == revision
                && v.controls.motion_clock.is_none() && v.controls.timeline.is_some())
            .ok_or(WorkSaveError::Rejected)?;
        if !current() || start_tick >= end || end > view.controls.video_extent_ticks() {
            return Err(WorkSaveError::Rejected);
        }
        let mode = if audio { "audio" } else { "playback" };
        self.with_movie_content(id, revision, Format::VideoMp4, &Options::default(),
            &format!("{mode}:{start_tick}:{end}"), true, &current, stream, |saved, files| {
            let result=prepare(saved,files,start_tick,end)?;
            if !current(){return Err(WorkSaveError::Rejected);}
            self.roots.revalidate()?;Ok(result)
        })
    }

    pub fn preview_saved_frame(
        &self,
        _package: &WorkPackage,
        id: &str,
        revision: u64,
        tick: u64,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, u64) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<Vec<u8>, WorkSaveError> {
        self.preview_saved_frame_files(_package, id, revision, tick, current, false,
            |saved, _, tick| paint(saved, tick))
    }
    pub fn preview_saved_frame_files(
        &self, _package: &WorkPackage, id: &str, revision: u64, tick: u64,
        current: impl Fn() -> bool, stream: bool,
        paint: impl FnOnce(&Saved, &media::MovieFiles, u64) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<Vec<u8>, WorkSaveError> {
        use WorkSaveError::Rejected;
        let view = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        let (_, last) = view.controls.preview_clock().ok_or(Rejected)?;
        if tick > last {
            return Err(Rejected);
        }
        let format = if view.controls.motion_clock.is_some() {
            Format::MotionGif
        } else {
            Format::VideoMp4
        };
        self.with_movie_content(
            id,
            revision,
            format,
            &Options::default(),
            &tick.to_string(),
            true,
            &current,
            stream,
            |saved, files| self.checked_preview(paint(saved, files, tick)?, &current),
        )
    }
    pub(super) fn checked_preview(
        &self,
        bytes: Vec<u8>,
        current: &impl Fn() -> bool,
    ) -> Result<Vec<u8>, WorkSaveError> {
        use WorkSaveError::Rejected;
        if !current() || bytes.len() > 4 * 1024 * 1024 || !Format::ArtboardPng.accepts(&bytes) {
            return Err(Rejected);
        }
        let (width, height) =
            image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
                .into_dimensions()
                .map_err(|_| Rejected)?;
        if width == 0 || width > 960 || height == 0 || height > 640 {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        Ok(bytes)
    }
    /// The selected visual is returned to the caller's current window, with no export destination.
    pub fn preview_saved_scene(
        &self,
        _package: &WorkPackage,
        id: &str,
        revision: u64,
        surface: &str,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, &str) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<Vec<u8>, WorkSaveError> {
        use WorkSaveError::Rejected;
        let view = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        let mut options = Options::default();
        let (kind, range) = if let Some(slide) = view
            .controls
            .slide
            .as_ref()
            .filter(|s| s.id == surface && view.slide_id.as_deref() == Some(surface))
        {
            (Format::Pptx, (slide.position + 1).to_string())
        } else if view
            .controls
            .boards
            .as_ref()
            .is_some_and(|boards| boards.active == surface)
        {
            options.boards = Boards::One(surface.into());
            (Format::ArtboardPng, String::new())
        } else {
            return Err(Rejected);
        };
        self.with_saved_content(
            id,
            revision,
            kind,
            &options,
            &range,
            true,
            &current,
            |source| {
                let bytes = paint(source, surface)?;
                self.checked_preview(bytes, &current)
            },
        )
    }
}
