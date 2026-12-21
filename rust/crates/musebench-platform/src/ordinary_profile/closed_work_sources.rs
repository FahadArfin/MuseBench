//! Source files selected for an original Work task and the request built from their manifest.
use super::super::work_publication::{DestinationBefore, WorkPublicationPhase as Phase};
use super::*;
use WorkSaveError::{Compatibility, Rejected, Unknown};
use musebench_core::work::{document::js_whitespace, json::js_stringify, legacy_artifact_methods};
use serde_json::{Value, json};
use std::io::{Read, Seek};

type Result<T> = std::result::Result<T, WorkSaveError>;
const MAX_SOURCE: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacySourceRow {
    pub name: String,
    pub bytes: u64,
    path: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacySourceWorkspace {
    pub id: String,
    pub active: bool,
    pub project_id: String,
    pub task_id: String,
    pub title: String,
    pub sources: Vec<LegacySourceRow>,
    pub(super) catalog: [u8; 32],
}
#[derive(Clone, PartialEq, Eq)]
pub struct LegacyPromptReview {
    workspace: LegacySourceWorkspace,
    text: String,
    prompt: String,
    contents: Vec<(Identity, [u8; 32])>,
}
/// Only display data is returned. No original image metadata, handle or path.
pub enum LegacyInputPreview {
    Text {
        excerpt: String,
        truncated: bool,
    },
    Thumbnail {
        png: Vec<u8>,
        width: u32,
        height: u32,
    },
}

fn input_preview(extension: &str, bytes: &[u8]) -> Result<LegacyInputPreview> {
    if bytes.len() > MAX_SOURCE {
        return Err(Compatibility);
    }
    let mime = match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => {
            validate_source("webp",bytes)?;
            "image/webp"
        }
        "csv" | "json" | "md" | "txt" => {
            let mut chars = bounded_text(bytes)?.chars();
            let mut excerpt = String::new();
            let mut lines = 1;
            for ch in chars.by_ref().take(2048) {
                if ch == '\n' {
                    if lines == 12 {
                        return Ok(LegacyInputPreview::Text {
                            excerpt,
                            truncated: true,
                        });
                    }
                    lines += 1;
                }
                // Plain text only, including Markdown. Do not let control
                // sequences or directional overrides disguise nearby text.
                match ch {
                    '\n' | '\t' => excerpt.push(ch),
                    '\r' => excerpt.push('␍'),
                    '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' => excerpt.push('�'),
                    c if c.is_control() => excerpt.push('�'),
                    c => excerpt.push(c),
                }
            }
            return Ok(LegacyInputPreview::Text {
                excerpt,
                truncated: chars.next().is_some(),
            });
        }
        _ => return Err(Compatibility),
    };
    let image = crate::image_media::decode_raster(bytes, mime).ok_or(Compatibility)?;
    let (width, height) = (image.width(), image.height());
    let thumbnail = image.thumbnail(width.min(480), height.min(320));
    let mut buffer = std::io::Cursor::new(Vec::new());
    thumbnail
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|_| Compatibility)?;
    Ok(LegacyInputPreview::Thumbnail {
        png: buffer.into_inner(),
        width,
        height,
    })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn reviewed_input_preview_bounds_text_and_decodes_only_the_named_format() {
    let text = "\u{feff}abc\u{202e}def\r\n".repeat(13);
    let LegacyInputPreview::Text { excerpt, truncated } =
        input_preview("md", text.as_bytes()).unwrap()
    else {
        panic!()
    };
    assert!(truncated && excerpt.starts_with("abc�def␍\n"));
    assert_eq!(excerpt.lines().count(), 12);
    assert!(input_preview("txt", b"bad\0data").is_err());
    assert!(input_preview("png", b"not an image").is_err());
    let mut raw = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(960, 320)
        .write_to(&mut raw, image::ImageFormat::Png)
        .unwrap();
    assert!(input_preview("jpeg", raw.get_ref()).is_err());
    let LegacyInputPreview::Thumbnail { png, width, height } =
        input_preview("png", raw.get_ref()).unwrap()
    else {
        panic!()
    };
    assert_eq!((width, height), (960, 320));
    assert_eq!(
        crate::image_media::preview_dimensions(&png, image::ImageFormat::Png),
        Some((480, 160))
    );
}

impl LegacySourceWorkspace {
    pub fn includes_images(&self) -> bool {
        self.sources.iter().any(|source| {
            matches!(source.path.rsplit_once('.'), Some((_, "png" | "jpg" | "jpeg" | "webp")))
        })
    }
}
impl LegacyPromptReview {
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn workspace(&self) -> &LegacySourceWorkspace {
        &self.workspace
    }
}
pub(super) struct WorkspaceRead {
    pub(super) review: LegacySourceWorkspace,
    pub(super) manifest: Value,
    pub(super) file: HeldBytes,
    pub(super) _workspaces: Workspaces,
    pub(super) index: usize,
}
/// Holds controller, manifest, workspace and reviewed source handles.
pub(crate) struct LegacyCaptureGuard {
    library: Arc<OrdinaryWorkLibrary>,
    read: WorkspaceRead,
    files: Vec<HeldBytes>,
    include_document: bool,
}
impl LegacyCaptureGuard {
    pub(crate) fn sources(&self) -> impl Iterator<Item=(&str, &[u8])> {
        self.read.review.sources.iter().zip(&self.files).map(|(row,file)| (row.path.as_str(),file.bytes.as_slice()))
    }
    pub(crate) fn manifest_hash(&self) -> [u8;32] { self.read.review.catalog }
    pub(crate) fn revalidate(&self) -> Result<()> {
        self.library.roots.revalidate()?;
        let fresh=self.library.capture_source_workspace(&self.read.review.id, self.include_document)?;
        if fresh.review != self.read.review { return Err(Rejected); }
        for (row,held) in self.read.review.sources.iter().zip(&self.files) {
            let relative=format!("musebench-native-workspaces/work-{}/{}",self.read.review.id,row.path);
            let current=self.library.root_file(MigrationRoot::NewProjects,&relative,MAX_SOURCE)?;
            if file_identity(&held._file)? != file_identity(&current._file)? || held.bytes != current.bytes { return Err(Rejected); }
        }
        Ok(())
    }
}
impl OrdinaryWorkLibrary {
    pub(crate) fn hold_legacy_capture(self:&Arc<Self>,id:&str)->Result<LegacyCaptureGuard> {
        self.hold_owned_input_capture(id, false)
    }
    pub(crate) fn hold_owned_input_capture(self:&Arc<Self>,id:&str,allow_images:bool)->Result<LegacyCaptureGuard> {
        self.hold_input_scope(id,allow_images,false)
    }
    pub(crate) fn hold_webp_input_capture(self:&Arc<Self>,id:&str)->Result<LegacyCaptureGuard> {
        self.hold_input_scope(id,true,true)
    }
    fn hold_input_scope(self:&Arc<Self>,id:&str,allow_images:bool,allow_webp:bool)->Result<LegacyCaptureGuard> {
        let include_document = true;
        let read=self.capture_source_workspace(id, include_document)?;
        let mut files=Vec::with_capacity(read.review.sources.len());
        for row in &read.review.sources {
            let relative=format!("musebench-native-workspaces/work-{id}/{}",row.path);
            let file=self.root_file(MigrationRoot::NewProjects,&relative,MAX_SOURCE)?;
            let extension=row.path.rsplit_once('.').map_or("",|(_,ext)|ext);
            capture_source_bytes(extension,&file.bytes,allow_images,allow_webp)?;
            if file.bytes.len() as u64 != row.bytes { return Err(Rejected); }
            files.push(file);
        }
        let guard=LegacyCaptureGuard { library:self.clone(), read, files, include_document };
        guard.revalidate()?;
        Ok(guard)
    }
    pub(super) fn legacy_source_workspace(&self, id: &str) -> Result<WorkspaceRead> {
        self.capture_source_workspace(id, false)
    }
    fn capture_source_workspace(&self, id: &str, include_document: bool) -> Result<WorkspaceRead> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let catalog = self.catalog.as_ref().ok_or(Rejected)?;
        let listed = catalog
            .issued
            .get(id)
            .filter(|v| include_document || v.document_revision.is_none())
            .ok_or(Rejected)?;
        let file = self.manifest_file()?.ok_or(Rejected)?;
        let digest: [u8; 32] = Sha256::digest(&file.bytes).into();
        if catalog.hash != digest {
            return Err(Rejected);
        }
        let parsed = saved_library::manifest(&file.bytes).ok_or(Compatibility)?;
        let manifest: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
        let index = manifest["items"]
            .as_array()
            .and_then(|v| v.iter().position(|row| row["item"]["id"] == id))
            .ok_or(Rejected)?;
        let item = &manifest["items"][index]["item"];
        let task = item["taskId"].as_str().ok_or(Rejected)?;
        let workspaces = self.check_controller_task(&parsed, Some((task, &listed.project_id)))?;
        if workspaces.projects.get(&listed.project_id) != Some(&format!("work-{id}"))
            || workspaces.request.is_none()
        {
            return Err(Rejected);
        }
        let sources = item["sources"]
            .as_array()
            .ok_or(Rejected)?
            .iter()
            .map(|s| {
                Ok(LegacySourceRow {
                    name: s["name"].as_str().ok_or(Rejected)?.into(),
                    path: s["path"].as_str().ok_or(Rejected)?.into(),
                    bytes: s["bytes"].as_u64().ok_or(Rejected)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let review = LegacySourceWorkspace {
            id: id.into(),
            active: manifest["activeId"] == id,
            project_id: listed.project_id.clone(),
            task_id: task.into(),
            title: listed.title.clone(),
            sources,
            catalog: digest,
        };
        Ok(WorkspaceRead {
            review,
            manifest,
            file,
            _workspaces: workspaces,
            index,
        })
    }
    pub fn legacy_sources(&self, id: &str) -> Result<LegacySourceWorkspace> {
        Ok(self.legacy_source_workspace(id)?.review)
    }
    pub fn prepare_legacy_prompt(
        &self,
        workspace: &LegacySourceWorkspace,
        text: &str,
    ) -> Result<LegacyPromptReview> {
        if text.contains('\0') || text.encode_utf16().count() > 12000 {
            return Err(Rejected);
        }
        let text = text.trim_matches(js_whitespace);
        if text.is_empty() {
            return Err(Rejected);
        }
        let read = self.legacy_source_workspace(&workspace.id)?;
        if read.review != *workspace {
            return Err(Rejected);
        }
        let item = &read.manifest["items"][read.index]["item"];
        let mut files = Vec::with_capacity(workspace.sources.len());
        let mut contents = Vec::with_capacity(workspace.sources.len());
        for row in &workspace.sources {
            let relative = format!(
                "musebench-native-workspaces/work-{}/{}",
                workspace.id, row.path
            );
            let held = self.root_file(MigrationRoot::NewProjects, &relative, MAX_SOURCE)?;
            if held.bytes.len() as u64 != row.bytes { return Err(Rejected); }
            let extension = row.path.rsplit_once('.').ok_or(Compatibility)?.1;
            validate_source(extension, &held.bytes)?;
            contents.push((
                file_identity(&held._file)?,
                Sha256::digest(&held.bytes).into(),
            ));
            files.push(held);
        }
        let prompt = legacy_artifact_methods::prompt(Some(
            &json!({"item":item,"sources":item["sources"],"text":text}),
        ))
        .map_err(|_| Rejected)?;
        if prompt.encode_utf16().count() > 16000 {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        Ok(LegacyPromptReview {
            workspace: workspace.clone(),
            text: text.into(),
            prompt,
            contents,
        })
    }
    /// Reopen only the requested owned input. Refuse a changed catalog,
    /// file identity or digest, even if the replacement has the same size.
    pub fn preview_reviewed_input(
        &self,
        review: &LegacyPromptReview,
        index: usize,
    ) -> Result<LegacyInputPreview> {
        let workspace = &review.workspace;
        let read = self.legacy_source_workspace(&workspace.id)?;
        if read.review != *workspace {
            return Err(Rejected);
        }
        let row = workspace.sources.get(index).ok_or(Rejected)?;
        let (identity, digest) = review.contents.get(index).ok_or(Rejected)?;
        let relative = format!("musebench-native-workspaces/work-{}/{}", workspace.id, row.path);
        let held = self.root_file(MigrationRoot::NewProjects, &relative, MAX_SOURCE)?;
        let actual: [u8; 32] = Sha256::digest(&held.bytes).into();
        if file_identity(&held._file)? != *identity || actual != *digest {
            return Err(Rejected);
        }
        let extension = row.path.rsplit_once('.').ok_or(Compatibility)?.1;
        let preview = input_preview(extension, &held.bytes)?;
        self.roots.revalidate()?;
        Ok(preview)
    }

    pub fn verify_legacy_prompt(&self, review: &LegacyPromptReview) -> Result<()> {
        (self.prepare_legacy_prompt(&review.workspace, &review.text)? == *review)
            .then_some(())
            .ok_or(Rejected)
    }
    pub fn attach_legacy_sources(
        &mut self,
        _package: &WorkPackage,
        workspace: &LegacySourceWorkspace,
        files: Vec<File>,
        current: impl Fn() -> bool,
    ) -> Result<LegacySourceWorkspace> {
        self.attach_legacy_source_files(workspace, files, &current)
    }
    pub(in super::super) fn attach_legacy_source_files(
        &mut self,
        workspace: &LegacySourceWorkspace,
        files: Vec<File>,
        current: &dyn Fn() -> bool,
    ) -> Result<LegacySourceWorkspace> {
        if !current()
            || files.is_empty()
            || files.len() > 8usize.saturating_sub(workspace.sources.len())
        {
            return Err(Rejected);
        }
        let mut lease = self
            .roots
            .acquire_work_destinations(&workspace.id, false, false)?;
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Rejected)?;
        let mut read = self.legacy_source_workspace(&workspace.id)?;
        if read.review != *workspace {
            return Err(Rejected);
        }
        let mut pending = Vec::with_capacity(files.len());
        for file in files {
            // Do not start another source read after the owner has cancelled.
            if !current() { return Err(Rejected); }
            pending.push(prepare_source(file, current)?);
        }
        if !current() { return Err(Rejected); }
        let item = &mut read.manifest["items"][read.index]["item"];
        item["sources"]
            .as_array_mut()
            .ok_or(Rejected)?
            .extend(pending.iter().map(|(_, _, row)| row.clone()));
        item["updatedAt"] = save::utc().into();
        let manifest = js_stringify(&read.manifest)
            .map_err(|_| Rejected)?
            .into_bytes();
        saved_library::manifest(&manifest).ok_or(Rejected)?;
        let before = DestinationBefore::Present {
            identity: file_identity(&read.file._file)?,
            bytes: read.file.bytes.len() as u64,
            sha256: read.review.catalog,
        };
        let root = &self.roots.handles.directories[2];
        let base = DirectoryLease::from_file(open_relative(
            &root.file,
            "musebench-native-workspaces",
            false,
            false,
        )?)?;
        check_parent(&root.facts, &base.facts)?;
        let dir = DirectoryLease::from_file(open_relative(
            &base.file,
            &format!("work-{}", workspace.id),
            false,
            false,
        )?)?;
        check_parent(&base.facts, &dir.facts)?;
        let inputs = create::child(&dir, "inputs", false)?;
        let stage = save::Staged::new(&lease, Phase::Manifest, &manifest)?;
        let mut written_files = Vec::with_capacity(pending.len());
        let result = (|| {
            for (leaf, bytes, _) in &pending {
                if !current() {
                    return Err(Rejected);
                }
                written_files.push(create::create_bytes(&inputs, leaf, bytes)?);
                let written = written_files.last_mut().ok_or(Rejected)?;
                written.rewind().map_err(|_| Rejected)?;
                let mut actual = vec![0; bytes.len()];
                written.read_exact(&mut actual).map_err(|_| Rejected)?;
                if &actual != bytes
                    || written.metadata().map_err(|_| Rejected)?.len() != actual.len() as u64
                {
                    return Err(Rejected);
                }
            }
            self.roots.revalidate()?;
            for d in [&base, &dir, &inputs] {
                d.revalidate()?;
            }
            if !current() {
                return Err(Rejected);
            }
            drop(read.file);
            stage.publish(&mut lease, 0, before)?;
            let after = self.manifest_file()?.ok_or(Unknown)?;
            if after.bytes != manifest {
                return Err(Unknown);
            }
            Ok(())
        })();
        if let Err(err) = result {
            stage.discard(&lease);
            if lease.dispatched || err == Unknown {
                lease.fence_unknown();
                self.write_unknown = true;
                return Err(Unknown);
            }
            let mut rollback_failed = false;
            for file in written_files {
                rollback_failed |= mark_delete_on_close(&file).is_err();
            }
            if rollback_failed {
                lease.fence_unknown();
                self.write_unknown = true;
                return Err(Unknown);
            }
            return Err(err);
        }
        // Release the write owner only once the source and its manifest are both durable.
        lease.finish_after_verified_readback().map_err(|_| {
            self.write_unknown = true;
            Unknown
        })?;
        drop((written_files, read._workspaces));
        self.update_legacy_catalog(
            &workspace.id,
            &manifest,
            &read.manifest["items"][read.index]["item"],
        )?;
        self.legacy_sources(&workspace.id).map_err(|_| Unknown)
    }
    pub(super) fn update_legacy_catalog(
        &mut self,
        id: &str,
        manifest: &[u8],
        item: &Value,
    ) -> Result<()> {
        let catalog = self.catalog.as_mut().ok_or(Unknown)?;
        let mut listed = catalog.issued.get(id).cloned().ok_or(Unknown)?;
        // A changed timestamp reorders pagination. Only the reviewed entry remains issued.
        listed.updated_at = item["updatedAt"].as_str().ok_or(Unknown)?.into();
        catalog.hash = Sha256::digest(manifest).into();
        catalog.issued.clear();
        catalog.issued.insert(id.into(), listed);
        catalog.next = None;
        Ok(())
    }
}
fn bounded_text(bytes: &[u8]) -> Result<&str> {
    if bytes.contains(&0) {
        return Err(Compatibility);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Compatibility)?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

// The older capture scopes never admit WebP, including disguised UTF-8
// content with a WebP extension. The new scope independently validates its
// static image bytes before the owner retains them.
fn capture_source_bytes(extension:&str, bytes:&[u8], allow_images:bool, allow_webp:bool)->Result<()> {
    if extension.eq_ignore_ascii_case("webp") {
        if !allow_webp {return Err(Compatibility);}
        validate_source("webp",bytes)?;
    } else if !(allow_images && matches!(extension,"png"|"jpg"|"jpeg")) {
        bounded_text(bytes)?;
    }
    Ok(())
}

// The prompt contains workspace references. Never attempt to interpret an
// image as text or substitute arbitrary bytes based only on the extension.
fn validate_source<'a>(extension: &str, bytes: &'a [u8]) -> Result<&'a [u8]> {
    use musebench_core::work::source_transfer::OwnedSourceKind;
    if bytes.len() > MAX_SOURCE { return Err(Compatibility); }
    let kind = match extension {
        "png" => OwnedSourceKind::Png,
        "jpg" | "jpeg" => OwnedSourceKind::Jpeg,
        "webp" => OwnedSourceKind::Webp,
        "csv" | "json" | "md" | "txt" => return Ok(bounded_text(bytes)?.as_bytes()),
        _ => return Err(Compatibility),
    };
    if !crate::image_media::valid_owned_work_input_image(kind, bytes) { return Err(Compatibility); }
    Ok(bytes)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn work_prompt_sources_preserve_image_bytes_and_reject_disguised_files() {
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut cursor, image::ImageFormat::Png).unwrap();
    let bytes = cursor.into_inner();
    assert_eq!(validate_source("png", &bytes).unwrap(), bytes);
    assert!(validate_source("jpeg", &bytes).is_err());
    assert!(validate_source("txt", &bytes).is_err());
    assert!(validate_source("png", b"plain text").is_err());
    assert_eq!(validate_source("csv", b"\xef\xbb\xbfa,b").unwrap(), b"a,b");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn webp_source_requires_the_new_scope_and_produces_a_safe_thumbnail() {
    let mut raw=std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4,3).write_to(&mut raw,image::ImageFormat::WebP).unwrap();
    let bytes=raw.into_inner();
    assert_eq!(validate_source("webp",&bytes).unwrap(),bytes);
    assert!(capture_source_bytes("webp",&bytes,false,false).is_err());
    assert!(capture_source_bytes("webp",&bytes,true,false).is_err());
    assert!(capture_source_bytes("webp",b"plain",true,false).is_err());
    assert!(capture_source_bytes("WebP",b"plain",true,false).is_err());
    assert!(capture_source_bytes("webp",&bytes,true,true).is_ok());
    assert!(capture_source_bytes("webp",b"plain",true,true).is_err());
    assert!(validate_source("png",&bytes).is_err());
    let LegacyInputPreview::Thumbnail{png,width,height}=input_preview("webp",&bytes).unwrap() else {panic!()};
    assert_eq!((width,height),(4,3));
    assert_eq!(crate::image_media::preview_dimensions(&png,image::ImageFormat::Png),Some((4,3)));
    let workspace=LegacySourceWorkspace {id:"id".into(),active:true,project_id:"p".into(),task_id:"t".into(),title:"t".into(),
        sources:vec![LegacySourceRow{name:"image.webp".into(),bytes:bytes.len() as u64,path:"inputs/image.webp".into()}],catalog:[0;32]};
    assert!(workspace.includes_images());
}

fn prepare_source(mut selected: File, current: &dyn Fn() -> bool) -> Result<(String, Vec<u8>, Value)> {
    let identity = file_identity(&selected)?;
    check_regular(&selected, identity)?;
    let path = normalized_path(&selected, 0)?;
    let path = Path::new(&path);
    let filename = path.file_name().and_then(|s| s.to_str()).ok_or(Rejected)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(Compatibility)?
        .to_ascii_lowercase();
    if !crate::services::WORK_SOURCE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(Compatibility);
    }
    let length = selected.metadata().map_err(|_| Rejected)?.len();
    if length > MAX_SOURCE as u64 {
        return Err(Compatibility);
    }
    let mut bytes = Vec::with_capacity(length as usize);
    selected.rewind().map_err(|_| Rejected)?;
    // Check cancellation between bounded reads. An individual filesystem
    // read may still wait on the operating system.
    let mut chunk = [0u8; 64 * 1024];
    while bytes.len() < length as usize {
        if !current() { return Err(Rejected); }
        let wanted = chunk.len().min(length as usize - bytes.len());
        let count = selected.read(&mut chunk[..wanted]).map_err(|_| Rejected)?;
        if count == 0 { break; }
        bytes.extend_from_slice(&chunk[..count]);
    }
    if !current() { return Err(Rejected); }
    let mut extra = [0u8; 1];
    if selected.read(&mut extra).map_err(|_| Rejected)? != 0 { return Err(Rejected); }
    if bytes.len() as u64 != length {
        return Err(Rejected);
    }
    check_regular(&selected, identity)?;
    let payload = validate_source(&ext, &bytes)?;
    let name: String = filename
        .encode_utf16()
        .take(120)
        .map(|u| {
            u8::try_from(u)
                .ok()
                .filter(|b| b.is_ascii_alphanumeric() || b"._ -".contains(b))
                .map(char::from)
                .unwrap_or('_')
        })
        .collect();
    let stem = Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&name);
    let stem: String = stem
        .bytes()
        .take(60)
        .map(|b| {
            if b.is_ascii_alphanumeric() || b == b'-' {
                char::from(b)
            } else {
                '_'
            }
        })
        .collect();
    let source_id = save::random_uuid()?;
    let leaf = format!("{source_id}-{stem}.{ext}");
    let row = json!({"id":source_id,"name":name,"path":format!("inputs/{leaf}"),"bytes":payload.len(),"addedAt":save::utc()});
    Ok((leaf, payload.to_vec(), row))
}
