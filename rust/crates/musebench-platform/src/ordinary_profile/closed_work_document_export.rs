use super::*;
use musebench_core::work::document_print::source::{Format, Media, Saved};
use musebench_core::work::creative_edit::controls::document::fields::table::workbook;
use serde_json::Value;
use musebench_core::work::artboard_settings::Options;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaScope {
    Standard,
    Preview,
    EditableHiddenSlides,
}

struct ScopedExport<'a> {
    id: &'a str,
    format: Format,
    options: &'a Options,
    range: &'a str,
    scope: MediaScope,
    stream: bool,
}

impl MediaScope {
    fn ordinary(preview: bool) -> Self {
        if preview { Self::Preview } else { Self::Standard }
    }
}

fn slide_image_ids<'a>(data: &'a Value, range: &str, format: Format, scope: MediaScope) -> Result<BTreeSet<&'a str>, WorkSaveError> {
    let preview = scope == MediaScope::Preview;
    Ok(musebench_core::work::slide_export::selected(data, range, format == Format::SlidePdf)
        .map_err(|_| WorkSaveError::Rejected)?.into_iter()
        .flat_map(|s| s["nodes"].as_array().into_iter().flatten())
        .filter(|n| n["type"] == "image" && (preview || n["hidden"] != true
            || (format == Format::Pptx && scope == MediaScope::EditableHiddenSlides)))
        .filter_map(|n| n["assetId"].as_str()).collect())
}

impl OrdinaryWorkLibrary {
    /// Only the explicit editable-copy action may opt into hidden slide media.
    /// It requires a user-selected file, never the workspace or history destination.
    pub fn export_hidden_slides(
        &self, id: &str, revision: u64, range: &str, file: &mut File,
        current: impl Fn() -> bool,
        render: impl FnOnce(&Saved) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        self.with_scoped_content(ScopedExport { id, format: Format::Pptx, options: &Options::default(), range,
            scope: MediaScope::EditableHiddenSlides, stream: false }, revision, &current, |saved, _| {
                let bytes = render(saved)?;
                if !Format::Pptx.accepts(&bytes) || !current() { return Err(WorkSaveError::Rejected); }
                self.roots.revalidate()?;
                self.publish_selected_bytes(&bytes, file, &current).map(|size| (None, size))
            })
    }

    /// Work owns every manifest, revision and asset handle across rendering and publication.
    /// The desktop supplies its fixed format writer and the current Windows Save grant.
    pub fn export_saved_document(
        &self,
        package: &WorkPackage,
        id: &str,
        revision: u64,
        format: Format,
        destination: Option<&mut File>,
        current: impl Fn() -> bool,
        render: impl FnOnce(&Saved) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        self.export_with_settings(package,id,revision,format,&Options::default(),"",destination,current,render)
    }
    pub fn export_with_settings(
        &self,
        _package:&WorkPackage,
        id: &str,
        revision: u64,
        format: Format,
        options:&Options,
        range:&str,
        destination: Option<&mut File>,
        current: impl Fn() -> bool,
        render: impl FnOnce(&Saved) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        self.export_with_movies(_package, id, revision, format, options, range,
            destination, current, false, |saved, _| render(saved))
    }
    pub fn export_with_movies(
        &self, _package: &WorkPackage, id: &str, revision: u64, format: Format,
        options: &Options, range: &str, destination: Option<&mut File>,
        current: impl Fn() -> bool, stream: bool,
        render: impl FnOnce(&Saved, &media::MovieFiles) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        self.with_movie_content(id, revision,format,options,range,false,&current,stream,|saved, movies|{
            let bytes=render(saved, movies)?;
            if !format.accepts(&bytes)||!current(){return Err(WorkSaveError::Rejected);}
            self.roots.revalidate()?;
            if let Some(file)=destination{
                self.publish_selected_bytes(&bytes,file,&current).map(|size|(None,size))
            }else{
                self.publish_workspace_bytes(format.extension(),&bytes).map(|(path,size)|(Some(path),size))
            }
        })
    }

    pub(super) fn with_saved_content<T>(&self,id:&str,revision:u64,format:Format,options:&Options,range:&str,preview:bool,current:&impl Fn()->bool,consume:impl FnOnce(&Saved)->Result<T,WorkSaveError>)->Result<T,WorkSaveError>{
        self.with_movie_content(id, revision, format, options, range, preview, current,
            false, |saved, _| consume(saved))
    }
    pub(super) fn with_movie_content<T>(
        &self, id: &str, revision: u64, format: Format, options: &Options,
        range: &str, preview: bool, current: &impl Fn() -> bool, stream: bool,
        consume: impl FnOnce(&Saved, &media::MovieFiles) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.with_scoped_content(ScopedExport { id, format, options, range,
            scope: MediaScope::ordinary(preview), stream }, revision, current, consume)
    }

    fn with_scoped_content<T>(
        &self, request: ScopedExport<'_>, revision: u64, current: &impl Fn() -> bool,
        consume: impl FnOnce(&Saved, &media::MovieFiles) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        let ScopedExport { id, format, .. } = &request;
        let (id, format) = (*id, *format);
        use WorkSaveError::{Rejected, Unknown};
        if self.write_unknown {
            return Err(Unknown);
        }
        if !current() {
            return Err(Rejected);
        }
        let selected = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        let catalog = self.catalog.as_ref().ok_or(Rejected)?;
        let row = catalog
            .issued
            .get(id)
            .filter(|r| format.supports(&r.kind) && r.document_revision == Some(revision))
            .ok_or(Rejected)?;
        let manifest = self.manifest_file()?.ok_or(Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(&manifest.bytes)) != catalog.hash {
            return Err(Rejected);
        }
        let entries = saved_library::manifest(&manifest.bytes).ok_or(Rejected)?;
        let _projects = self.check_controller(&entries)?;
        let dir = format!("work/documents/{:x}", Sha256::digest(id));
        let pointer = self.file(&format!("{dir}/revisions.json"), 2 * 1024 * 1024)?;
        let head = saved_library::head(&pointer.bytes, id).ok_or(Rejected)?;
        if head.revision != revision
            || head.sha256 != selected.hash
            || head.title != row.title
            || head.updated_at != row.updated_at
        {
            return Err(Rejected);
        }
        let snapshot = self.file(
            &format!("{dir}/snapshots/r{}-{}.json", revision, head.sha256),
            16 * 1024 * 1024,
        )?;
        if snapshot.bytes.len() as u64 != head.bytes
            || format!("{:x}", Sha256::digest(&snapshot.bytes)) != head.sha256
        {
            return Err(Rejected);
        }
        let doc: Value = serde_json::from_slice(&snapshot.bytes).map_err(|_| Rejected)?;
        musebench_core::work::validate_work_document(&doc).map_err(|_| Rejected)?;
        if doc["id"] != id || doc["revision"] != revision || !doc["kind"].as_str().is_some_and(|kind|format.supports(kind)) {
            return Err(Rejected);
        }
        // The caller retains the manifest, pointer and snapshot while the
        // shared renderer holds every referenced media file through publication.
        self.with_scoped_media(request,doc,current,consume)
    }
    pub(super) fn with_export_media<T>(
        &self, id:&str, doc:Value, format:Format, options:&Options, range:&str,
        preview:bool, current:&impl Fn()->bool, stream:bool,
        consume:impl FnOnce(&Saved,&media::MovieFiles)->Result<T,WorkSaveError>
    )->Result<T,WorkSaveError>{
        self.with_scoped_media(ScopedExport { id, format, options, range,
            scope: MediaScope::ordinary(preview), stream }, doc, current, consume)
    }

    fn with_scoped_media<T>(
        &self, request: ScopedExport<'_>, doc:Value, current:&impl Fn()->bool,
        consume:impl FnOnce(&Saved,&media::MovieFiles)->Result<T,WorkSaveError>
    )->Result<T,WorkSaveError>{
        let ScopedExport { id, format, options, range, scope, stream } = request;
        let preview = scope == MediaScope::Preview;
        use WorkSaveError::Rejected;
        let mut image_ids: BTreeSet<_> = if matches!(format, Format::Xlsx | Format::XlsxFormulas | Format::XlsxEditedFormulas) {
            let blocks = doc["data"]["blocks"].as_array().ok_or(Rejected)?;
            let mut sources = doc["assets"].as_array().ok_or(Rejected)?.iter()
                .filter(|asset| asset["mediaType"] == workbook::MIME && asset["origin"] == "import");
            let mut ids = BTreeSet::new();
            if let Some(source) = sources.next() {
                let digest = source["hash"].as_str().ok_or(Rejected)?;
                if sources.next().is_none() && blocks.iter().any(|b| {
                    b["type"] == "table" && b["id"].as_str()
                        .is_some_and(|key| workbook::bound_sheet(key, id, digest).is_some())
                }) {
                    ids.insert(source["id"].as_str().ok_or(Rejected)?);
                }
            }
            ids
        } else if preview && matches!((format, range),
            (Format::VideoMp4, "waveform-metadata") | (Format::Pptx, "presenter"))
        {
            BTreeSet::new()
        } else if preview&&format==Format::Pptx&&range.starts_with("presenter:") {
            let index=range.strip_prefix("presenter:").and_then(|s|s.parse::<usize>().ok()).ok_or(Rejected)?;
            let slide=doc["data"]["slides"].as_array().and_then(|s|s.get(index)).filter(|s|s["hidden"]!=true).ok_or(Rejected)?;
            slide["nodes"].as_array().ok_or(Rejected)?.iter().filter(|n|n["hidden"]!=true&&n["type"]=="image").filter_map(|n|n["assetId"].as_str()).collect()
        } else if format.artboard() {
            let pdf=format==Format::ArtboardPdf;
            let boards=if pdf&&!range.is_empty(){musebench_core::work::artboard_pdf::selection(&doc["data"],range)}else{options.selection(&doc["data"],pdf)}.map_err(|_|Rejected)?;
            // Clipboard and editor-preview paths can retain hidden asset references.
            // Static exports never paint objects with hidden == true.
            boards.into_iter().flat_map(|s|s["nodes"].as_array().into_iter().flatten())
                .filter(|n| n["type"] == "image" && (preview || n["hidden"] != true))
                .filter_map(|n|n["assetId"].as_str()).collect()
        } else if preview && format == Format::VideoMp4 && range.starts_with("transcribe:") {
            let asset = range.strip_prefix("transcribe:").ok_or(Rejected)?;
            let meta = doc["assets"].as_array().ok_or(Rejected)?.iter()
                .find(|a| a["id"] == asset && a["mediaType"] == "audio/wav").ok_or(Rejected)?;
            if meta["bytes"].as_u64().is_none_or(|n| n == 0 || n > 31 * 1024 * 1024) {
                return Err(Rejected);
            }
            BTreeSet::from([asset])
        } else if preview&&format==Format::VideoMp4&&range.starts_with("waveform:") {
            let clip=range.strip_prefix("waveform:").ok_or(Rejected)?;
            let c=doc["data"]["tracks"].as_array().ok_or(Rejected)?.iter().flat_map(|t|t["clips"].as_array().into_iter().flatten()).find(|c|c["id"]==clip&&matches!(c["kind"].as_str(),Some("audio"|"video"))).ok_or(Rejected)?;
            let asset=c["assetId"].as_str().ok_or(Rejected)?;
            let meta=doc["assets"].as_array().ok_or(Rejected)?.iter().find(|a|a["id"]==asset).ok_or(Rejected)?;
            if meta["bytes"].as_u64().is_none_or(|n|n>musebench_core::work::waveform::MAX_SOURCE_BYTES as u64){return Err(Rejected);}
            BTreeSet::from([asset])
        } else if preview && format == Format::VideoMp4 && range.starts_with("proxy:") {
            let clip_id = range.strip_prefix("proxy:").ok_or(Rejected)?;
            let clip = doc["data"]["tracks"].as_array().ok_or(Rejected)?.iter()
                .flat_map(|t| t["clips"].as_array().into_iter().flatten())
                .find(|c| c["id"] == clip_id && c["kind"] == "video").ok_or(Rejected)?;
            BTreeSet::from([clip["assetId"].as_str().ok_or(Rejected)?])
        } else if preview&&format==Format::VideoMp4&&range.starts_with("playback:"){
            let (start,end)=range.strip_prefix("playback:").and_then(|s|s.split_once(':')).ok_or(Rejected)?;
            musebench_core::work::video_export::Plan::playback(&doc,start.parse().map_err(|_|Rejected)?,end.parse().map_err(|_|Rejected)?).map_err(|_|WorkSaveError::Compatibility)?.asset_ids
        } else if preview&&format==Format::VideoMp4&&range.starts_with("audio:"){
            let (start,end)=range.strip_prefix("audio:").and_then(|s|s.split_once(':')).ok_or(Rejected)?;
            musebench_core::work::video_export::Plan::audio_preview(&doc,start.parse().map_err(|_|Rejected)?,end.parse().map_err(|_|Rejected)?).map_err(|_|WorkSaveError::Compatibility)?.asset_ids
        } else if preview&&format==Format::VideoMp4{
            let tick=range.parse::<u64>().map_err(|_|Rejected)?;
            musebench_core::work::video_export::Plan::single_frame(&doc,tick).map_err(|_|WorkSaveError::Compatibility)?.asset_ids
        } else if preview&&format==Format::MotionGif{
            let tick=range.parse::<u64>().map_err(|_|Rejected)?;
            let current=musebench_core::work::artboard_export::motion::sampled_board(&doc["data"],tick).map_err(|_|Rejected)?;
            let active=current["id"].as_str().ok_or(Rejected)?;
            doc["data"]["scenes"].as_array().ok_or(Rejected)?.iter().filter(|s|s["id"]==active).flat_map(|s|s["nodes"].as_array().into_iter().flatten()).filter(|n|n["type"]=="image").filter_map(|n|n["assetId"].as_str()).collect()
        } else if format==Format::VideoMp4 {
            musebench_core::work::video_export::Plan::from_saved(&doc,&options.video,options.width.unwrap_or(1280),options.height.unwrap_or(720),options.motion_fps.unwrap_or(30)).map_err(|_|WorkSaveError::Compatibility)?.asset_ids
        } else if matches!(format,Format::MotionGif|Format::MotionMp4) {
            doc["data"]["scenes"].as_array().ok_or(Rejected)?.iter().flat_map(|s|s["nodes"].as_array().into_iter().flatten()).filter(|n|n["type"]=="image").filter_map(|n|n["assetId"].as_str()).collect()
        } else if matches!(format, Format::Pptx | Format::SlidePdf) {
            slide_image_ids(&doc["data"], range, format, scope)?
        } else {
            doc["data"]["blocks"]
                .as_array()
                .ok_or(Rejected)?
                .iter()
                .filter(|b| b["type"] == "image")
                .filter_map(|b| b["assetId"].as_str())
                .collect()
        };
        // Slide layout reports are inert metadata, not image nodes. Load only
        // the uniquely bound report; its contents are checked by slide_layout.
        // Presenter metadata itself does not render a slide and needs no report.
        if matches!(format, Format::Pptx | Format::SlidePdf)
            && !(preview && format == Format::Pptx && range == "presenter")
        {
            if let Some(report) = musebench_core::work::slide_layout::report_id(&doc) {
                image_ids.insert(report);
            }
        }

        if matches!(format, Format::Docx | Format::Pdf) {
            use musebench_core::work::word_layout;
            let blocks = doc["data"]["blocks"].as_array().ok_or(Rejected)?;
            let mut sources = doc["assets"].as_array().ok_or(Rejected)?.iter()
                .filter(|asset| asset["mediaType"] == word_layout::MIME && asset["origin"] == "import");
            if let Some(source) = sources.next() {
                let digest = source["hash"].as_str().ok_or(Rejected)?;
                if sources.next().is_none() && blocks.iter().any(|block| {
                    block["id"].as_str().is_some_and(|key|
                        matches!(block["type"].as_str(), Some("paragraph" | "heading"))
                            && word_layout::bound_block(key, id, digest).is_some()
                        || format == Format::Docx && block["type"] == "table"
                            && word_layout::bound_table(key, id, digest).is_some())
                }) {
                    image_ids.insert(source["id"].as_str().ok_or(Rejected)?);
                }
            }
        }
        let mut movies = media::MovieFiles::new();
        let mut directories = Vec::new();
        let streamed = (stream && format == Format::VideoMp4).then_some((&mut movies, &mut directories));
        let (assets,held)=self.scene_media_files(id,&doc,image_ids,format,preview,current,streamed)?;
        if !current() { return Err(Rejected); }
        self.roots.revalidate()?;
        let result=consume(&Saved {document:doc,assets}, &movies);
        drop(directories);
        drop(held);
        result
    }
    pub(super) fn held_scene_media(&self,id:&str,doc:&Value,image_ids:BTreeSet<&str>,format:Format,preview:bool,current:&impl Fn()->bool)->Result<(BTreeMap<String,Media>,Vec<HeldBytes>),WorkSaveError>{
        self.scene_media_files(id, doc, image_ids, format, preview, current, None)
    }
    fn scene_media_files(
        &self, id: &str, doc: &Value, image_ids: BTreeSet<&str>, format: Format,
        preview: bool, current: &impl Fn() -> bool,
        mut streamed: Option<(&mut media::MovieFiles, &mut Vec<DirectoryLease>)>,
    ) -> Result<(BTreeMap<String,Media>, Vec<HeldBytes>), WorkSaveError> {
        use WorkSaveError::Rejected;
        let mut assets = BTreeMap::new();
        let mut held = Vec::new();
        let mut total = 0usize;
        let mut movie_bytes = 0u64;
        // Retain the existing buffer path for compact scenes. If the selected
        // sources exceed it, keep ISO movies as read-only handles instead.
        let use_movies = streamed.is_some() && doc["assets"].as_array().ok_or(Rejected)?
            .iter().filter(|a| a["id"].as_str().is_some_and(|id| image_ids.contains(id)))
            .try_fold(0u64, |n, a| n.checked_add(a["bytes"].as_u64()?))
            .ok_or(Rejected)? > 64 * 1024 * 1024;
        if !image_ids.is_empty() {
            if !musebench_core::protocol::valid_identifier(id) {
                return Err(Rejected);
            }
            let base = format!("work/studio/assets/{id}/assets");
            let pinned = self.file(&format!("{base}/catalog.json"), 8 * 1024 * 1024)?;
            let index: Value = serde_json::from_slice(&pinned.bytes).map_err(|_| Rejected)?;
            if index["version"] != 1 {
                return Err(Rejected);
            }
            let live = index["assets"]
                .as_array()
                .filter(|r| r.len() <= 4096)
                .ok_or(Rejected)?;
            let history: &[Value] = match index.get("history") {
                None => &[],
                Some(v) => v.as_array().filter(|r| r.len() <= 4096).ok_or(Rejected)?,
            };
            for asset_id in image_ids {
                if !current(){return Err(Rejected);}
                let meta = doc["assets"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .find(|a| a["id"] == asset_id)
                    .ok_or(Rejected)?;
                let hash = meta["hash"].as_str().ok_or(Rejected)?;
                let media = meta["mediaType"].as_str().ok_or(Rejected)?;
                let storage = meta["storageRef"].as_str().ok_or(Rejected)?;
                let ext = match media {
                    workbook::MIME if matches!(format, Format::Xlsx | Format::XlsxFormulas | Format::XlsxEditedFormulas)
                        && meta["origin"] == "import"
                        && meta["bytes"].as_u64().is_some_and(|n| n > 0 && n <= workbook::MAX_BYTES as u64) => "xlsx",
                    musebench_core::work::word_layout::MIME if matches!(format, Format::Docx | Format::Pdf)
                        && meta["origin"] == "import"
                        && meta["bytes"].as_u64().is_some_and(|n| n > 0 && n <= musebench_core::work::word_layout::MAX_BYTES as u64) => "docx",
                    "video/mp4" if format==Format::VideoMp4 => "mp4",
                    "video/quicktime" if format==Format::VideoMp4 => "mov",
                    "video/webm" if format==Format::VideoMp4 => "webm",
                    "video/x-matroska" if format==Format::VideoMp4 => "mkv",
                    "audio/mpeg" if format==Format::VideoMp4 => "mp3",
                    "audio/aac" if format==Format::VideoMp4 => "aac",
                    "audio/ogg" if format==Format::VideoMp4 => "ogg",
                    "audio/mp4" if format==Format::VideoMp4 => "m4a",
                    "audio/wav" if format==Format::VideoMp4 => "wav",
                    "application/zip" if matches!(format, Format::Pptx | Format::SlidePdf)
                        && musebench_core::work::slide_layout::report_id(doc) == Some(asset_id)
                        && meta["origin"] == "import"
                        && meta["bytes"].as_u64().is_some_and(|n| n > 0 && n <= 65_536) => "zip",
                    "image/png" => "png",
                    "image/jpeg" if storage.ends_with(".jpeg") => "jpeg",
                    "image/jpeg" => "jpg",
                    "image/webp" if preview||matches!(format, Format::Pdf | Format::SlidePdf | Format::MotionGif | Format::MotionMp4 | Format::VideoMp4) || format.artboard() => "webp",
                    _ => return Err(WorkSaveError::Compatibility),
                };
                if storage != format!("originals/{hash}.{ext}")
                    || hash.len() != 64
                    || !hash
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                {
                    return Err(Rejected);
                }
                let rec = live
                    .iter()
                    .chain(history)
                    .find(|r| r["id"] == asset_id && r["hash"] == hash)
                    .ok_or(Rejected)?;
                if ["hash", "storageRef", "mediaType", "bytes"]
                    .iter()
                    .any(|key| meta[*key] != rec[*key])
                {
                    return Err(Rejected);
                }
                let size = usize::try_from(meta["bytes"].as_u64().ok_or(Rejected)?)
                    .map_err(|_| Rejected)?;
                if use_movies && matches!(media, "video/mp4" | "video/quicktime") {
                    let (files, dirs) = streamed.as_mut().ok_or(Rejected)?;
                    movie_bytes = movie_bytes.checked_add(size as u64)
                        .filter(|n| *n <= media::MOVIE_LIMIT)
                        .ok_or(WorkSaveError::Compatibility)?;
                    let (file, parents) = media::hold_movie(self, &format!("{base}/{storage}"),
                        size as u64, hash, current)?;
                    files.insert(asset_id.to_owned(), std::sync::Arc::new(file));
                    dirs.extend(parents);
                    continue;
                }
                total = total
                    .checked_add(size)
                    .filter(|v| *v <= 64 * 1024 * 1024)
                    .ok_or(Rejected)?;
                let mut file = self.file(&format!("{base}/{storage}"), size)?;
                if file.bytes.len() != size || format!("{:x}", Sha256::digest(&file.bytes)) != hash
                {
                    return Err(Rejected);
                }
                assets.insert(
                    asset_id.into(),
                    Media {
                        name: meta["name"].as_str().ok_or(Rejected)?.into(),
                        media_type: media.into(),
                        bytes: std::mem::take(&mut file.bytes),
                    },
                );
                held.push(file);
            }
            held.push(pinned);
        }
        Ok((assets,held))
    }
}

#[cfg(test)]
mod slide_media_scope_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selected_hidden_slides_and_hidden_objects_have_distinct_scopes() {
        let data = json!({"slides": [
            {"hidden": false, "nodes": [
                {"type":"image", "assetId":"visible"},
                {"type":"image", "assetId":"hidden-object", "hidden":true}]},
            {"hidden": true, "nodes": [
                {"type":"image", "assetId":"hidden-slide"},
                {"type":"image", "assetId":"both-hidden", "hidden":true}]}
        ]});
        let ids = |format, scope| slide_image_ids(&data, "", format, scope).unwrap();
        assert_eq!(ids(Format::Pptx, MediaScope::Standard), BTreeSet::from(["visible", "hidden-slide"]));
        assert_eq!(ids(Format::Pptx, MediaScope::EditableHiddenSlides), BTreeSet::from(["visible", "hidden-object", "hidden-slide", "both-hidden"]));
        assert_eq!(ids(Format::Pptx, MediaScope::Preview), BTreeSet::from(["visible", "hidden-object", "hidden-slide", "both-hidden"]));
        assert_eq!(slide_image_ids(&data, "2", Format::Pptx, MediaScope::Standard).unwrap(), BTreeSet::from(["hidden-slide"]));
        assert!(slide_image_ids(&data, "2", Format::SlidePdf, MediaScope::Standard).is_err());
        assert_eq!(ids(Format::SlidePdf, MediaScope::Standard), BTreeSet::from(["visible"]));
        assert_eq!(ids(Format::SlidePdf, MediaScope::EditableHiddenSlides), BTreeSet::from(["visible"]));
    }
}
