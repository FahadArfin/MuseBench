use super::*;
use std::collections::BTreeMap;

fn bounded(v: &Value, n: usize) -> bool {
    v.as_str().is_some_and(|s| s.encode_utf16().count() <= n)
}
fn fields(v: &Value, names: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.keys().all(|k| names.contains(&k.as_str())))
}
fn unit(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n))
}
fn point(v: &Value) -> bool {
    unit(&v["x"]) && unit(&v["y"])
}
fn marks(v: &Value) -> bool {
    let mut count = 0;
    v.as_array().is_some_and(|rows| {
        rows.len() <= 40
            && rows.iter().all(|r| {
                if r["kind"] == "comment" {
                    return point(r)
                        && bounded(&r["text"], 1000)
                        && r["text"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty() && !s.contains('\0'));
                }
                let Some(points) = r["points"].as_array() else {
                    return false;
                };
                count += points.len();
                matches!(r["kind"].as_str(), Some("pen" | "arrow" | "rect"))
                    && matches!(r["color"].as_str(), Some("#ef4444" | "#3b82f6" | "#eab308"))
                    && (2..=500).contains(&points.len())
                    && (r["kind"] == "pen" || points.len() == 2)
                    && count <= 4000
                    && points.iter().all(point)
            })
    })
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ImageRef {
    id: String,
    leaf: String,
    bytes: usize,
}
fn image_ref(v: &Value) -> Result<ImageRef> {
    let id = v["id"]
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or(Unsupported)?;
    let ext = match v["mime"].as_str() {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/webp") => "webp",
        _ => return Err(Unsupported),
    };
    if !bounded(&v["name"], 160) || v["name"] == "" {
        return Err(Unsupported);
    }
    let bytes = v["bytes"]
        .as_u64()
        .filter(|n| (1..=8 * 1024 * 1024).contains(n))
        .ok_or(Unsupported)? as usize;
    Ok(ImageRef {
        id: id.into(),
        leaf: format!("{id}.{ext}"),
        bytes,
    })
}
pub(super) fn images(d: &Value) -> Result<Vec<ImageRef>> {
    let empty = Vec::new();
    let list = match d.get("images") {
        None => &empty,
        Some(v) => v.as_array().ok_or(Unsupported)?,
    };
    if list.len() > 4 {
        return Err(Unsupported);
    }
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    for v in list {
        let r = image_ref(v)?;
        if !ids.insert(r.id.clone()) {
            return Err(Unsupported);
        }
        out.push(r);
        if let Some(a) = v.get("annotation") {
            if !marks(&a["marks"]) || a["source"].get("annotation").is_some() {
                return Err(Unsupported);
            }
            out.push(image_ref(&a["source"])?);
        }
    }
    Ok(out)
}
fn styles(v: &Value) -> bool {
    const PROPS: &[&str] = &[
        "color",
        "backgroundColor",
        "opacity",
        "fontFamily",
        "fontSize",
        "fontWeight",
        "lineHeight",
        "letterSpacing",
        "padding",
        "margin",
        "borderRadius",
        "width",
        "height",
    ];
    fields(v, PROPS)
        && v.as_object().unwrap().values().all(|v| {
            v.as_str().is_some_and(|s| {
                let lower = s.to_ascii_lowercase();
                let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
                !s.trim().is_empty()
                    && s.encode_utf16().count() <= 200
                    && !s
                        .chars()
                        .any(|c| c < ' ' || c == '\x7f' || "<>;{}".contains(c))
                    && !["url(", "expression(", "javascript:", "@import"]
                        .iter()
                        .any(|bad| compact.contains(bad))
            })
        })
}
fn tag(s: &str) -> bool {
    !s.is_empty()
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn selector(s: &str) -> bool {
    let mut parts = s.split(" > ");
    if parts.next() != Some("html") || s.encode_utf16().count() > 1024 {
        return false;
    }
    let mut n = 0;
    for part in parts {
        n += 1;
        if let Some((name, nth)) = part.split_once(":nth-of-type(") {
            let Some(num) = nth.strip_suffix(')') else {
                return false;
            };
            if !tag(name)
                || !(1..=6).contains(&num.len())
                || num.starts_with('0')
                || !num.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
        } else if !tag(part) {
            return false;
        }
    }
    (1..=15).contains(&n)
}
pub(super) fn annotations(d: &Value) -> Result<()> {
    let Some(v) = d.get("annotations") else {
        return Ok(());
    };
    let rows = v
        .as_array()
        .filter(|rows| rows.len() <= 20)
        .ok_or(Unsupported)?;
    if v.to_string().encode_utf16().count() > 20000 {
        return Err(Unsupported);
    }
    let mut ids = BTreeSet::new();
    for a in rows {
        let t = &a["target"];
        let r = &t["rect"];
        let id = a["id"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.encode_utf16().count() <= 200
                    && !s.chars().any(|c| c < ' ' || c == '\x7f')
            })
            .ok_or(Unsupported)?;
        let page = a["page"]
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 4000)
            .and_then(|s| url::Url::parse(s).ok())
            .ok_or(Unsupported)?;
        if !fields(a, &["id", "page", "target", "note", "styleChanges"])
            || !ids.insert(id)
            || !matches!(page.scheme(), "http" | "https")
            || !page.username().is_empty()
            || page.password().is_some()
            || !bounded(&a["note"], 4000)
            || a["note"].as_str().unwrap().contains('\0')
            || !fields(t, &["selector", "tag", "title", "text", "styles", "rect"])
            || !t["selector"].as_str().is_some_and(selector)
            || !t["tag"].as_str().is_some_and(|s| s.len() <= 32 && tag(s))
            || !bounded(&t["title"], 160)
            || !bounded(&t["text"], 600)
            || !fields(r, &["x", "y", "width", "height"])
            || !point(r)
            || !unit(&r["width"])
            || !unit(&r["height"])
            || r["width"].as_f64() == Some(0.)
            || r["height"].as_f64() == Some(0.)
            || r["x"].as_f64().unwrap() + r["width"].as_f64().unwrap() > 1.001
            || r["y"].as_f64().unwrap() + r["height"].as_f64().unwrap() > 1.001
            || t.get("styles").is_some_and(|s| !styles(s))
            || a.get("styleChanges").is_some_and(|s| !styles(s))
            || a["note"].as_str().unwrap().trim().is_empty()
                && a["styleChanges"].as_object().is_none_or(|x| x.is_empty())
        {
            return Err(Unsupported);
        }
    }
    Ok(())
}
struct ImageDirectory {
    base: DirectoryLease,
    dir: DirectoryLease,
}
impl ImageDirectory {
    fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        self.base.revalidate()?;
        self.dir.revalidate()?;
        check_parent(&roots.handles.directories[0].facts, &self.base.facts)?;
        check_parent(&self.base.facts, &self.dir.facts)?;
        Ok(())
    }
}
pub(super) struct HeldImages {
    _dir: ImageDirectory,
    _files: Vec<File>,
}
impl OrdinarySourceRoots {
    // Share the draft store's deny-write handles, project directory checks and
    // content-addressed leaf validation. A sent image does not require access
    // to its unannotated source or any other attachment in the same message.
    pub(in crate::ordinary_profile) fn saved_screenshot_bytes(
        &self, project: &str, image: &Value,
    ) -> std::result::Result<Vec<u8>, ProfileError> {
        let read = || -> Result<Vec<u8>> {
            let reference = image_ref(image)?;
            let pinned = hold(self, project, std::slice::from_ref(&reference))?.ok_or(Stale)?;
            let bytes = bounded_bytes(pinned._files.first().ok_or(Stale)?, reference.bytes)?;
            if bytes.len() != reference.bytes || format!("{:x}", Sha256::digest(&bytes)) != reference.id {
                return Err(Stale);
            }
            pinned._dir.verify(self)?;
            Ok(bytes)
        };
        read().map_err(|_| ProfileError::IdentityChanged)
    }
}
fn image_dir(roots: &OrdinarySourceRoots, project: &str) -> std::result::Result<ImageDirectory, ProfileError> {
    let base = DirectoryLease::from_file(open_relative(
        &roots.handles.directories[0].file,
        "code-images",
        false,
        false,
    )?)?;
    check_parent(&roots.handles.directories[0].facts, &base.facts)?;
    let dir = DirectoryLease::from_file(open_relative(
        &base.file,
        &format!("{:x}", Sha256::digest(project.as_bytes())),
        false,
        false,
    )?)?;
    check_parent(&base.facts, &dir.facts)?;
    Ok(ImageDirectory { base, dir })
}
pub(super) fn hold(
    roots: &OrdinarySourceRoots,
    project: &str,
    refs: &[ImageRef],
) -> Result<Option<HeldImages>> {
    if refs.is_empty() {
        return Ok(None);
    }
    let dir = image_dir(roots, project)?;
    let mut held = Vec::new();
    for r in refs {
        let f = nt_open_shared(Some(&dir.dir.file), &r.leaf, false, true, Some(1))
            .map_err(|_| Unsupported)?;
        check_regular(&f, file_identity(&f)?)?;
        if f.metadata().map_err(|_| Unsupported)?.len() != r.bytes as u64 {
            return Err(Stale);
        }
        let mut bytes = vec![0; r.bytes];
        if f.seek_read(&mut bytes, 0).map_err(|_| Stale)? != r.bytes
            || format!("{:x}", Sha256::digest(&bytes)) != r.id
        {
            return Err(Stale);
        }
        held.push(f);
    }
    dir.verify(roots)?;
    Ok(Some(HeldImages {
        _dir: dir,
        _files: held,
    }))
}
include!("closed_code_prompt_images.rs");
fn collect(v: &Value, ids: &mut BTreeSet<String>) {
    if let Some(obj) = v.as_object() {
        if let Some(images) = obj.get("images").and_then(Value::as_array) {
            for i in images {
                for r in [i, &i["annotation"]["source"]] {
                    if let Some(id) = r["id"].as_str() {
                        ids.insert(id.into());
                    }
                }
            }
        }
        for (k, v) in obj {
            if k != "images" {
                collect(v, ids);
            }
        }
    } else if let Some(rows) = v.as_array() {
        for v in rows {
            collect(v, ids);
        }
    }
}
// Compare references again under a deny-write database handle after the row
// commit. A concurrently reattached or historical image must survive removal.
pub(super) fn unreferenced(
    db: &Connection,
    project: &str,
    refs: &[ImageRef],
) -> Result<BTreeMap<String, ImageRef>> {
    if refs.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut retained = BTreeSet::new();
    let sql="SELECT json FROM tasks WHERE json_extract(json,'$.projectId')=?1 UNION ALL SELECT json FROM code_drafts WHERE substr(draft_key,1,length(?1)+1)=?1||':' UNION ALL SELECT json FROM saved_prompts WHERE substr(owner_key,1,length(?1)+1)=?1||':'";
    let limit: i64 = db.query_row(
        &format!("SELECT coalesce(sum(length(CAST(json AS BLOB))),0) FROM ({sql})"),
        [project],
        |r| r.get(0),
    )?;
    if limit > MEMBERS_LIMIT {
        return Err(Unsupported);
    }
    let mut stmt = db.prepare(sql)?;
    let mut rows = stmt.query([project])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        collect(&json_value(&raw)?, &mut retained);
    }
    let mut out = BTreeMap::new();
    for r in refs {
        if retained.contains(&r.id) {
            continue;
        }
        let history:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM history_images h JOIN tasks t ON t.id=h.task_id WHERE h.image_id=? AND json_extract(t.json,'$.projectId')=?)",params![r.id,project],|row|row.get(0))?;
        if !history {
            out.insert(r.id.clone(), r.clone());
        }
    }
    Ok(out)
}
pub(super) fn release(
    roots: &OrdinarySourceRoots,
    project: &str,
    refs: BTreeMap<String, ImageRef>,
) -> Result<()> {
    if refs.is_empty() {
        return Ok(());
    }
    let dir = match image_dir(roots, project) {
        Ok(dir) => dir,
        Err(ProfileError::MissingEntry) => { roots.revalidate()?; return Ok(()); }
        Err(e) => return Err(e.into()),
    };
    for r in refs.into_values() {
        let file = match open_relative_for_delete(&dir.dir.file, &r.leaf, true) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => continue,
            Err(e) => return Err(e.into()),
        };
        check_regular(&file, file_identity(&file)?)?;
        if file.metadata().map_err(|_| Unsupported)?.len() != r.bytes as u64 {
            return Err(Stale);
        }
        let mut bytes = vec![0; r.bytes];
        if file.seek_read(&mut bytes, 0).map_err(|_| Stale)? != r.bytes
            || format!("{:x}", Sha256::digest(&bytes)) != r.id
        {
            return Err(Stale);
        }
        dir.verify(roots)?;
        mark_delete_on_close(&file)?;
    }
    Ok(())
}
