//! One explicit, bounded observation of a managed artifact or retained stage.
//! Never follow a historical destination or give unpublished bytes to the UI.
use super::*;
use serde_json::value::RawValue;
use std::io::Cursor;

const MAX_OUTPUT: u64 = 32 * 1024 * 1024;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn output_name(name: &str, format: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(id, ext)| work_item_uuid(id) && ext == format)
}
fn note(message: &str) -> JobObservation {
    JobObservation { message: message.to_owned(), preview_png: None, copy_format: None }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry<'a> {
    kind: String,
    format: String,
    destination_path: Option<String>,
    private_stage: Option<Binding>,
    #[serde(borrow)]
    document: &'a RawValue,
    #[serde(borrow)]
    settings: Option<&'a RawValue>,
}
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Binding {
    schema_version: u32,
    job_id: String,
    item_id: String,
    revision: u64,
    kind: String,
    format: String,
    generation: String,
    output_grant: String,
    document_sha256: String,
    settings_sha256: String,
    queue: NodeIdentity,
    staging_root: NodeIdentity,
    stage: NodeIdentity,
    stage_name: String,
    output_name: String,
    token: String,
    binding_sha256: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    job_id: String,
    item_id: String,
    revision: u64,
    generation: String,
    output_grant: String,
    published: bool,
    outcome: String,
    output: Option<Output>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Output {
    staging_name: String,
    format: String,
    bytes: u64,
    sha256: String,
}

pub(super) fn observe(
    queue: &Queue, job: &SavedJob, bytes: &[u8], check: JobCheck, until: Instant, retained: &mut Option<Record>,
) -> Checked<JobObservation> {
    let entry: Entry<'_> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if !job.source_matches || entry.kind != "export"
        || !matches!(entry.format.as_str(), "png" | "jpg" | "jpeg" | "webp" | "pdf" | "pptx" | "docx" | "mp4" | "gif")
    {
        return Err(INVALID);
    }
    let result = match check {
        JobCheck::PrivateStage => inspect_stage(queue, job, entry, until)?,
        JobCheck::ManagedArtifact => inspect_artifact(queue, job, entry, until, retained)?,
    };
    queue.verify(until)?;
    tick(until)?;
    Ok(result)
}

fn inspect_stage(queue: &Queue, job: &SavedJob, entry: Entry<'_>, until: Instant) -> Checked<JobObservation> {
    let mut b = entry.private_stage.ok_or(INVALID)?;
    let hash = b.binding_sha256.take().ok_or(INVALID)?;
    let name = b.stage_name.strip_prefix("job-").ok_or(INVALID)?;
    let valid_scope = |s: &str| (1..=200).contains(&s.len()) && s.bytes().all(|c|
        c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'));
    // The original writer stores JSON.stringify(document) and settings directly
    // inside the record. Hash those exact slices without reordering object keys.
    if b.schema_version != 1 || b.job_id != job.id || b.item_id != job.item
        || Some(b.revision) != job.revision || b.kind != entry.kind || b.format != entry.format
        || !valid_scope(&b.generation) || !valid_scope(&b.output_grant)
        || b.document_sha256 != digest(entry.document.get().as_bytes())
        || b.settings_sha256 != digest(entry.settings.map_or("{}", RawValue::get).as_bytes())
        || !valid_hash(&hash) || !work_item_uuid(&b.token)
        || !(6..=32).contains(&name.len()) || !name.bytes().all(|c| c.is_ascii_alphanumeric())
        || !output_name(&b.output_name, &entry.format)
    { return Err(INVALID); }
    b.queue.check(&queue.jobs)?;
    let studio;
    let root = match &queue.session {
        Some((_, staging, _)) => staging,
        None => {
            studio = child(&queue.parent, "render-staging")?;
            &studio
        }
    };
    b.staging_root.check(root)?;
    let stage = child(root, &b.stage_name)?;
    b.stage.check(&stage)?;
    let binding = Record::read(&stage.file, ".work-job-binding-v1.json", METADATA, until)?;
    if digest(&binding.bytes) != hash
        || serde_json::from_slice::<Binding>(&binding.bytes).map_err(|_| INVALID)? != b
    { return Err(STALE); }
    let outcome = Record::optional(&stage.file, "outcome.json", METADATA, until)?;
    let mut expected = None;
    if let Some(record) = &outcome {
        let value: Outcome = serde_json::from_slice(&record.bytes).map_err(|_| INVALID)?;
        if value.job_id != b.job_id || value.generation != b.generation || value.item_id != b.item_id
            || value.revision != b.revision || value.output_grant != b.output_grant || value.published
        { return Err(STALE); }
        match value.outcome.as_str() {
            "confirmed" => {
                let out = value.output.ok_or(INVALID)?;
                if out.staging_name != b.output_name || out.format != entry.format
                    || !(1..=9_007_199_254_740_991).contains(&out.bytes) || !valid_hash(&out.sha256)
                { return Err(INVALID); }
                expected = Some(out);
            }
            "unknown" => {}
            _ => return Err(INVALID),
        }
    }
    let output = Record::optional(&stage.file, &b.output_name, MAX_OUTPUT, until)?;
    let message = match (&output, expected) {
        (None, _) => "No output was found in the verified private stage.",
        (Some(_), None) => "A private output was found. Its outcome is unconfirmed.",
        (Some(file), Some(out)) if file.bytes.len() as u64 == out.bytes && digest(&file.bytes) == out.sha256 =>
            "Private output matches the staged receipt. Publication remains unverified.",
        _ => "Private output differs from the staged receipt.",
    };
    for (name, record) in [
        (".work-job-binding-v1.json", Some(&binding)),
        ("outcome.json", outcome.as_ref()),
        (b.output_name.as_str(), output.as_ref()),
    ] {
        if let Some(record) = record {
            check_regular(&record.file, record.id)?;
        } else if Record::optional(&stage.file, name, 0, until)?.is_some() {
            return Err(STALE);
        }
    }
    b.stage.check(&stage)?;
    b.staging_root.check(root)?;
    Ok(note(message))
}

fn inspect_artifact(queue: &Queue, job: &SavedJob, entry: Entry<'_>, until: Instant, retained: &mut Option<Record>) -> Checked<JobObservation> {
    if job.state != "completed" || job.uncertain { return Err(INVALID); }
    let expected = job.recorded_hash.as_deref().ok_or(INVALID)?;
    let size = job.recorded_bytes.filter(|n| *n <= MAX_OUTPUT).ok_or(INVALID)?;
    let studio;
    let root = match &queue.session {
        Some((_, _, artifacts)) => artifacts,
        None => {
            studio = child(&queue.parent, "render-artifacts")?;
            &studio
        }
    };
    let path = entry.destination_path.as_deref().ok_or(INVALID)?;
    let (parent, name) = path.rsplit_once('\\').ok_or(INVALID)?;
    // Accept only the exact parent of a UUID leaf in our already held artifact
    // directory. The recorded parent is never passed to a filesystem operation.
    if !output_name(name, &entry.format) || parent.len() > 32768 || parent.contains('\0')
        || !(same_path(parent, &root.facts.guid_path) || normalized_path(&root.file, 0).is_ok_and(|dos| {
            same_path(parent, &dos) || dos.strip_prefix(r"\\?\").is_some_and(|p| same_path(parent, p))
        }))
    { return Err(INVALID); }
    let Some(output) = Record::optional(&root.file, name, MAX_OUTPUT, until)? else {
        if Record::optional(&root.file, name, 0, until)?.is_some() { return Err(STALE); }
        root.revalidate()?;
        return Ok(note("The recorded file was absent from the verified artifacts folder."));
    };
    if output.bytes.len() as u64 != size || digest(&output.bytes) != expected {
        return Ok(note("The managed file differs from the recorded size or SHA-256."));
    }
    use musebench_core::work::document_print::source::Format;
    let format = match entry.format.as_str() {
        "png" => Format::ArtboardPng,
        "jpg" | "jpeg" => Format::ArtboardJpeg,
        "webp" => Format::ArtboardWebp,
        "mp4" => Format::VideoMp4,
        "gif" => Format::MotionGif,
        "docx" => Format::Docx,
        "pptx" => Format::Pptx,
        "pdf" => Format::Pdf,
        _ => return Err(INVALID),
    };
    let copy_format = (!job.remote && !job.has_stage && !job.persistence_error
        && entry.private_stage.is_none() && format.accepts(&output.bytes)).then_some(format);
    let preview_png = preview(&output.bytes, &entry.format);
    check_regular(&output.file, output.id)?;
    root.revalidate()?;
    if copy_format.is_some() { *retained = Some(output); }
    Ok(JobObservation {
        copy_format,
        message: format!("Managed file matched the receipt · {size} bytes · SHA-256 verified"),
        preview_png,
    })
}

// Only a bounded, freshly encoded raster reaches the native image renderer.
fn preview(bytes: &[u8], format: &str) -> Option<Vec<u8>> {
    use image::{ImageDecoder, ImageFormat, ImageReader};
    let format = match format {
        "png" => ImageFormat::Png,
        "jpeg" | "jpg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        _ => return None,
    };
    if image::guess_format(bytes).ok()? != format { return None; }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 12_000_000 { return None; }
    let orientation = decoder.orientation().ok()?;
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let image = if w.max(h) > 960 { image.thumbnail(960, 960) } else { image };
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}
