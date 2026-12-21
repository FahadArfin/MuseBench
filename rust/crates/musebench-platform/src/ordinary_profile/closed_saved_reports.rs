use super::*;
use std::io::Read;

const ROWS: usize = 10;
const TEXT_CHARS: usize = 3600;
const FILE_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub enum SavedReportRequest {
    Runs {
        page: usize,
    },
    Files {
        run: String,
        page: usize,
    },
    File {
        run: String,
        revision: String,
        path: String,
        view: SavedReportView,
        page: usize,
    },
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SavedReportView {
    Changes,
    Before,
    After,
}
pub struct SavedReportRun {
    pub id: String,
    pub prompt: String,
    pub time: String,
    pub status: String,
}
pub struct SavedReportFile {
    pub path: String,
    pub status: String,
    pub counts: Option<(u64, u64)>,
    pub approximate: bool,
    pub binary: bool,
    pub review_token: Option<String>,
    pub review_block: Option<&'static str>,
    pub reviewed: bool,
    pub feedback_lines: Option<(usize, usize)>,
}
pub enum SavedReportContent {
    Message(String),
    TextPage { text: String, pages: usize },
    Comparison { before: String, after: String },
}
pub enum SavedReportPage {
    Runs {
        items: Vec<SavedReportRun>,
        pages: usize,
    },
    Files {
        revision: String,
        items: Vec<SavedReportFile>,
        pages: usize,
        status: String,
    },
    File {
        item: SavedReportFile,
        before_hash: Option<String>,
        after_hash: Option<String>,
        content: SavedReportContent,
    },
}
pub struct OrdinarySavedReports;
include!("closed_file_versions.rs");
include!("closed_saved_run_review.rs");

fn pages(total: usize, per_page: usize) -> usize {
    total.div_ceil(per_page).max(1)
}
fn offset(page: usize, total: usize, per_page: usize) -> Result<usize> {
    if page >= pages(total, per_page) {
        return Err(Stale);
    }
    page.checked_mul(per_page).ok_or(Unsupported)
}
fn bounded(value: &Value, limit: usize) -> Option<&str> {
    value
        .as_str()
        .filter(|v| v.len() <= limit && !v.contains('\0'))
}
fn digest(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or(Unsupported)
}
fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && !matches!(part, "." | ".."))
}
fn summaries<'a>(saved: &'a Value) -> Result<&'a Vec<Value>> {
    let items = saved
        .get("capturedFiles")
        .or_else(|| saved.get("files"))
        .and_then(Value::as_array)
        .ok_or(Unsupported)?;
    if items.len() > 100000 {
        return Err(Unsupported);
    }
    Ok(items)
}
fn file_item(saved: &Value, row: &Value) -> Result<SavedReportFile> {
    let path = row["path"]
        .as_str()
        .filter(|p| valid_path(p))
        .ok_or(Unsupported)?;
    let status = row["status"]
        .as_str()
        .filter(|s| matches!(*s, "added" | "deleted" | "modified"))
        .ok_or(Unsupported)?;
    let details = details(saved, path)?;
    if details.is_some_and(|d| d["status"] != status) {
        return Err(Stale);
    }
    let binary = row["binary"] == true || details.is_some_and(|d| d["binary"] == true)
        || ["beforeFiles", "afterFiles"].into_iter().any(|key| saved[key][path]["binary"] == true);
    let counts = details.filter(|_| !binary).and_then(|v| v["additions"].as_u64().zip(v["deletions"].as_u64()));
    Ok(SavedReportFile {
        path: path.into(),
        status: status.into(),
        counts,
        approximate: details.is_some_and(|v| v["approximate"] == true),
        binary,
        review_token: details.and_then(run_file_token),
        review_block: None,
        reviewed: false,
        feedback_lines: None,
    })
}
fn details<'a>(saved: &'a Value, path: &str) -> Result<Option<&'a Value>> {
    let rows = saved["files"]
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or(Unsupported)?;
    let mut matching = rows.iter().filter(|row| row["path"] == path);
    let first = matching.next();
    if matching.next().is_some() {
        return Err(Stale);
    }
    Ok(first)
}
enum Version<'a> {
    Missing,
    Text {
        hash: &'a str,
        size: Option<usize>,
        inline: Option<&'a str>,
        object: bool,
    },
    Binary(&'a str),
    Unretained(&'a str),
}
impl Version<'_> {
    fn hash(&self) -> Option<String> {
        match self {
            Self::Missing => None,
            Self::Text { hash, .. } | Self::Binary(hash) | Self::Unretained(hash) => {
                Some((*hash).into())
            }
        }
    }
}
fn snapshot_version(record: &Value) -> Result<Version<'_>> {
    let hash = digest(&record["hash"])?;
    if record["binary"].as_bool().ok_or(Unsupported)? {
        return Ok(Version::Binary(hash));
    }
    let object = match record.get("object") {
        None => false,
        Some(v) if v == hash => true,
        _ => return Err(Unsupported),
    };
    let size = if object {
        Some(
            usize::try_from(record["size"].as_u64().ok_or(Unsupported)?)
                .map_err(|_| Unsupported)?,
        )
    } else {
        None
    };
    Ok(Version::Text {
        hash,
        size,
        inline: record["text"].as_str(),
        object,
    })
}

pub(super) fn project_file_content(
    roots: &OrdinarySourceRoots,
    left: Option<&Value>,
    right: Option<&Value>,
    view: SavedReportView,
    page: usize,
    deadline: Instant,
) -> Result<SavedReportContent> {
    let before = left.map(snapshot_version).transpose()?.unwrap_or(Version::Missing);
    let after = right.map(snapshot_version).transpose()?.unwrap_or(Version::Missing);
    if matches!((&before, &after), (Version::Missing, Version::Missing))
        || before.hash() == after.hash()
    {
        return Err(Stale);
    }
    if binary_comparison_unavailable(view, &before, &after) {
        return Ok(SavedReportContent::Message("Binary text comparison is unavailable. Open Before or After to inspect each retained side.".into()));
    }
    match view {
        SavedReportView::Changes => comparison(roots, &before, &after, deadline),
        SavedReportView::Before => display_version(roots, &before, page, deadline),
        SavedReportView::After => display_version(roots, &after, page, deadline),
    }
}

// A binary side prevents a textual diff, but it must not hide an independently
// retained text side (or the explicit missing-side message).
fn binary_comparison_unavailable(view: SavedReportView, before: &Version<'_>, after: &Version<'_>) -> bool {
    view == SavedReportView::Changes && (matches!(before, Version::Binary(_)) || matches!(after, Version::Binary(_)))
}

#[cfg(test)]
#[test]
fn binary_comparison_does_not_block_individual_sides() {
    let text=Version::Text { hash:"text", size:None, inline:Some("content"), object:false };
    let binary=Version::Binary("binary");
    let missing=Version::Missing;
    assert!(binary_comparison_unavailable(SavedReportView::Changes,&text,&binary));
    assert!(binary_comparison_unavailable(SavedReportView::Changes,&binary,&missing));
    assert!(!binary_comparison_unavailable(SavedReportView::Before,&text,&binary));
    assert!(!binary_comparison_unavailable(SavedReportView::After,&binary,&text));
    assert!(!binary_comparison_unavailable(SavedReportView::Before,&missing,&binary));
    assert!(!binary_comparison_unavailable(SavedReportView::Changes,&missing,&text));
}

fn version<'a>(saved: &'a Value, path: &str, after: bool) -> Result<Version<'a>> {
    let (map, hash_key, text_key) = if after {
        ("afterFiles", "afterHash", "after")
    } else {
        ("beforeFiles", "beforeHash", "before")
    };
    let detail = details(saved, path)?;
    if let Some(entries) = saved.get(map) {
        let entries = entries.as_object().ok_or(Unsupported)?;
        let Some(record) = entries.get(path) else {
            if detail.is_some_and(|row| !row[hash_key].is_null()) {
                return Err(Stale);
            }
            return Ok(Version::Missing);
        };
        let hash = digest(&record["hash"])?;
        if detail.is_some_and(|row| row[hash_key] != hash) {
            return Err(Stale);
        }
        return snapshot_version(record);
    }
    // Earlier releases only retained inline review rows. A combined binary
    // or omitted row cannot identify which side had original text bytes.
    let row = detail.ok_or(Unsupported)?;
    if row[hash_key].is_null() {
        return Ok(Version::Missing);
    }
    let hash = digest(&row[hash_key])?;
    if row["binary"] == true || row["omitted"] == true {
        return Ok(Version::Unretained(hash));
    }
    Ok(Version::Text {
        hash,
        size: None,
        inline: row[text_key].as_str(),
        object: false,
    })
}
fn text(
    roots: &OrdinarySourceRoots,
    version: &Version<'_>,
    limit: usize,
    deadline: Instant,
) -> Result<Option<String>> {
    let Version::Text {
        hash,
        size,
        inline,
        object,
    } = version
    else {
        return Ok(None);
    };
    let bytes = if *object {
        let Some(size) = size.filter(|n| *n <= limit) else {
            return Ok(None);
        };
        let dir = open_relative(
            &roots.handles.directories[0].file,
            "source-objects",
            false,
            false,
        )?;
        check_directory(&dir)?;
        let file = nt_open_shared(Some(&dir), hash, false, true, Some(1))?;
        check_regular(&file, file_identity(&file)?)?;
        if file.metadata().map_err(|_| Stale)?.len() != size as u64 {
            return Err(Stale);
        }
        let mut bytes = Vec::with_capacity(size);
        let mut reader = file.take(size as u64 + 1);
        reader.read_to_end(&mut bytes).map_err(|_| Stale)?;
        if bytes.len() != size {
            return Err(Stale);
        }
        bytes
    } else {
        let Some(data) = inline.filter(|s| s.len() <= limit) else {
            return Ok(None);
        };
        data.as_bytes().to_vec()
    };
    if Instant::now() >= deadline || format!("{:x}", Sha256::digest(&bytes)) != *hash {
        return Err(Stale);
    }
    let decoded = String::from_utf8(bytes).map_err(|_| Unsupported)?;
    if decoded.contains('\0') || inline.is_some_and(|s| s != decoded) {
        return Err(Stale);
    }
    Ok(Some(decoded))
}
/// Read only a retained source object, using the same checks as the file comparison.
pub(super) fn reviewed_source_line(
    roots: &OrdinarySourceRoots, entry: &Value, line: usize, deadline: Instant,
) -> Result<String> {
    let version = snapshot_version(entry)?;
    let contents = text(roots, &version, FILE_LIMIT, deadline)?.ok_or(Unsupported)?;
    let value = contents.lines().nth(line.checked_sub(1).ok_or(Unsupported)?).ok_or(Unsupported)?;
    if Instant::now() >= deadline || value.len() > TEXT_CHARS {
        return Err(Unsupported);
    }
    Ok(value.to_owned())
}

fn display_version(
    roots: &OrdinarySourceRoots,
    v: &Version<'_>,
    page: usize,
    deadline: Instant,
) -> Result<SavedReportContent> {
    match v {
        Version::Missing => Ok(SavedReportContent::Message(
            "This version has no file.".into(),
        )),
        Version::Binary(_) => Ok(SavedReportContent::Message(
            "This version contains binary data.".into(),
        )),
        Version::Unretained(_) => Ok(SavedReportContent::Message(
            "This earlier run did not retain readable text for this version.".into(),
        )),
        Version::Text { .. } => {
            let Some(value) = text(roots, v, FILE_LIMIT, deadline)? else {
                return Ok(SavedReportContent::Message(
                    "This version exceeds the reader limit or has no retained text.".into(),
                ));
            };
            let count = value.chars().count();
            let start = offset(page, count, TEXT_CHARS)?;
            Ok(SavedReportContent::TextPage {
                text: value.chars().skip(start).take(TEXT_CHARS).collect(),
                pages: pages(count, TEXT_CHARS),
            })
        }
    }
}
fn comparison(
    roots: &OrdinarySourceRoots,
    before: &Version<'_>,
    after: &Version<'_>,
    deadline: Instant,
) -> Result<SavedReportContent> {
    let side = |v: &Version<'_>| {
        if matches!(v, Version::Missing) {
            Ok(Some(String::new()))
        } else {
            text(roots, v, super::diff_counts::DIFF_LIMIT, deadline)
        }
    };
    let (Some(left), Some(right)) = (side(before)?, side(after)?) else {
        return Ok(SavedReportContent::Message(
            "Text comparison needs both versions retained, up to 2 MiB each. Open Before or After to inspect a saved version.".into(),
        ));
    };
    Ok(SavedReportContent::Comparison {
        before: left,
        after: right,
    })
}
impl OrdinarySavedReports {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        request: &SavedReportRequest,
        deadline: Instant,
    ) -> Result<SavedReportPage> {
        Self::read_snapshot(profile, project, task, request, false, deadline)
    }

    /// Project just the file metadata in one verified snapshot. File text
    /// remains on demand and requires the revision returned here.
    pub fn file_index(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, run: &str, deadline: Instant,
    ) -> Result<SavedReportPage> {
        Self::read_snapshot(profile, project, task, &SavedReportRequest::Files {
            run: run.to_owned(), page: 0,
        }, true, deadline)
    }

    fn read_snapshot(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        request: &SavedReportRequest, full_index: bool, deadline: Instant,
    ) -> Result<SavedReportPage> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_|Unsupported)?;
        let database=database_file(&roots,3)?;
        let identity=file_identity(&database)?;
        let result=roots.read_existing_task_snapshot(task,deadline,|db|->Result<SavedReportPage>{
            current_schema(db)?;
            let (raw, root) = history_tools::selected(db, project, task)?;
            let workspace = roots.hold_project_workspace(&root)?;
            let record: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
            let empty = Vec::new();
            let runs = match record.get("runs") {
                None | Some(Value::Null) => &empty,
                Some(v) => v
                    .as_array()
                    .filter(|v| v.len() <= 2048)
                    .ok_or(Unsupported)?,
            };
            if let SavedReportRequest::Runs { page } = request {
                let start = offset(*page, runs.len(), ROWS)?;
                let mut items = Vec::new();
                for row in runs.iter().rev().skip(start).take(ROWS) {
                    let id = bounded(&row["id"], 200)
                        .filter(|s| valid_id(s))
                        .ok_or(Unsupported)?;
                    items.push(SavedReportRun {
                        id: id.into(),
                        status: bounded(&row["status"], 80).unwrap_or("unknown").into(),
                        prompt: row["prompt"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(100)
                            .collect(),
                        time: bounded(&row["startedAt"], 64).unwrap_or("").into(),
                    });
                }
                roots.check_project_workspace(&workspace)?;
                return Ok(SavedReportPage::Runs {
                    items,
                    pages: pages(runs.len(), ROWS),
                });
            }
            let run = match request {
                SavedReportRequest::Files { run, .. } | SavedReportRequest::File { run, .. } => run,
                _ => return Err(Unsupported),
            };
            if !valid_id(run) || runs.iter().filter(|r| r["id"] == run.as_str()).count() != 1 {
                return Err(Stale);
            }
            let row:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=?3 THEN json ELSE NULL END FROM run_changes WHERE task_id=?1 AND run_id=?2",params![task,run,16*1024*1024],|row|row.get::<_,Option<String>>(0)).optional()?;
            let raw = match row {
                Some(Some(raw)) => Some(raw),
                Some(None) => return Err(Unsupported),
                None => None,
            };
            let saved: Value = match raw {
                Some(s) => serde_json::from_str(&s).map_err(|_| Unsupported)?,
                None => {
                    json!({"taskId":task,"runId":run,"status":"unavailable","reason":"No source capture is available for this run."})
                }
            };
            if saved["taskId"] != task || saved["runId"] != run.as_str() {
                return Err(Stale);
            }
            if saved["status"] != "complete" || saved["root"] != root {
                let status = match saved["status"].as_str() {
                    Some("complete") => "This capture belongs to another project folder.",
                    Some("pending") => "The after-snapshot is pending.",
                    Some("unavailable") => bounded(&saved["reason"], 2000)
                        .unwrap_or("The source capture is unavailable."),
                    _ => return Err(Unsupported),
                };
                if !matches!(request, SavedReportRequest::Files { .. }) {
                    return Err(Stale);
                }
                return Ok(SavedReportPage::Files {
                    revision: String::new(),
                    items: vec![],
                    pages: 1,
                    status: status.into(),
                });
            }
            let revision = digest(&saved["revision"])?;
            let all = summaries(&saved)?;
            // Never display a persisted mark unless this checkout still has
            // the captured after-version. Historical reports remain readable
            // even when a live checkout cannot be verified.
            let check_marks = matches!(request, SavedReportRequest::File { .. })
                || saved["reviewed"].as_object().is_some_and(|m| !m.is_empty());
            let live = if check_marks {
                let until = deadline.min(Instant::now() + Duration::from_secs(3));
                exec_turn::ReviewedCheckout::observe(&roots, &root, until).ok()
            } else { None };
            let view = match request {
                SavedReportRequest::Files { page, .. } => {
                    let limit = if full_index { all.len().max(1) } else { ROWS };
                    let start = offset(*page, all.len(), limit)?;
                    let mut paths = std::collections::BTreeSet::new();
                    let mut items = Vec::new();
                    for row in all.iter().skip(start).take(limit) {
                        if Instant::now() >= deadline { return Err(Unsupported); }
                        let mut item = file_item(&saved, row)?;
                        item.reviewed = reviewed_now(&saved, &item, live.as_ref());
                        if full_index && !paths.insert(row["path"].as_str().ok_or(Unsupported)?) {
                            return Err(Stale);
                        }
                        items.push(item);
                    }
                    SavedReportPage::Files {
                        revision: revision.into(),
                        items,
                        pages: pages(all.len(), limit),
                        status: format!("{} changed files", all.len()),
                    }
                }
                SavedReportRequest::File {
                    revision: expected,
                    path,
                    view,
                    page,
                    ..
                } => {
                    if expected != revision || !valid_path(path) {
                        return Err(Stale);
                    }
                    let mut rows = all.iter().filter(|r| r["path"] == path.as_str());
                    let mut item = file_item(&saved, rows.next().ok_or(Stale)?)?;
                    item.reviewed = reviewed_now(&saved, &item, live.as_ref());
                    if item.review_token.is_some() {
                        let row = details(&saved, path)?.ok_or(Stale)?;
                        item.review_block = match &live {
                            Some(source) if current_run_file(row, source) => None,
                            Some(_) => Some("This file changed after the run. Compare the current workspace before reviewing it."),
                            None => Some("The current project could not be verified. Reopen the file to retry."),
                        };
                        if item.review_block.is_some() { item.review_token = None; }
                    }
                    if rows.next().is_some() {
                        return Err(Stale);
                    }
                    let before = version(&saved, path, false)?;
                    let after = version(&saved, path, true)?;
                    let status = match (&before, &after) {
                        (Version::Missing, Version::Missing) => return Err(Stale),
                        (Version::Missing, _) => "added",
                        (_, Version::Missing) => "deleted",
                        _ => "modified",
                    };
                    if status != item.status {
                        return Err(Stale);
                    }
                    let content = match view {
                        SavedReportView::Changes => comparison(&roots, &before, &after, deadline)?,
                        SavedReportView::Before => {
                            display_version(&roots, &before, *page, deadline)?
                        }
                        SavedReportView::After => display_version(&roots, &after, *page, deadline)?,
                    };
                    if matches!(content, SavedReportContent::TextPage { .. }) && !item.binary {
                        item.feedback_lines = details(&saved, path)?
                            .and_then(|row| feedback_source(row, *view).ok())
                            .and_then(|(_, _, source)| feedback_line_numbers(source, *page));
                    }
                    SavedReportPage::File {
                        item,
                        before_hash: before.hash(),
                        after_hash: after.hash(),
                        content,
                    }
                }
                _ => return Err(Unsupported),
            };
            roots.check_project_workspace(&workspace)?;
            Ok(view)
        })?.ok_or(Stale)??;
        check_regular(&database_file(&roots,3)?,identity)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_|Unsupported)?;
        Ok(result)
    }
}
