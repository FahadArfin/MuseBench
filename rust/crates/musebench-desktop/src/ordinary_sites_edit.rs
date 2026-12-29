#[path = "ordinary_sites_metadata.rs"]
mod metadata;
pub(super) use metadata::save as save_metadata;
pub(crate) use metadata::valid_metadata;
use super::sites_bundle::{read_draft, BundleFile};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Input {
    files: Vec<InputFile>,
}
#[derive(Deserialize)]
struct InputFile {
    path: String,
    data: String,
}
#[derive(Serialize)]
struct File {
    path: String,
    bytes: usize,
    sha1: String,
    mime: &'static str,
    data: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    files: Vec<File>,
    hash: String,
    total_bytes: usize,
}

pub(super) fn mime(path: &str) -> Option<&'static str> {
    Some(
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "html" | "htm" => "text/html; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "js" | "mjs" => "text/javascript; charset=utf-8",
            "json" => "application/json; charset=utf-8",
            "svg" => "image/svg+xml",
            "txt" => "text/plain; charset=utf-8",
            "xml" => "application/xml; charset=utf-8",
            "webmanifest" => "application/manifest+json; charset=utf-8",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "ico" => "image/x-icon",
            "avif" => "image/avif",
            "woff" => "font/woff",
            "woff2" => "font/woff2",
            "ttf" => "font/ttf",
            "otf" => "font/otf",
            _ => return None,
        },
    )
}

pub(super) struct EditedBundle {
    pub hash: String,
    pub bytes: Vec<u8>,
    pub has_styles: bool,
}

pub(super) fn edit_bundle(
    bytes: &[u8],
    expected: &str,
    file: &str,
    text: &str,
) -> Option<EditedBundle> {
    edit_source_bundle(bytes,expected,file,text,false)
}
pub(super) fn edit_source_bundle(bytes:&[u8],expected:&str,file:&str,text:&str,local:bool)->Option<EditedBundle>{
    if text.len() > if local{5*1024*1024}else{64*1024}
        || text.starts_with('\u{feff}')
        || text
            .bytes()
            .any(|ch| matches!(ch, 0..=8 | 11..=12 | 14..=31 | 127))
    {
        return None;
    }
    let original = super::sites_bundle::read_editor_draft(bytes,expected,Some(file),local)?;
    if !matches!(original.file, BundleFile::Text(_)) {
        return None;
    }
    let has_styles = original
        .editable
        .iter()
        .any(|(path, _)| path == "styles.css");
    let mut input: Input = serde_json::from_slice(bytes).ok()?;
    input.files.iter_mut().find(|row| row.path == file)?.data = STANDARD.encode(text);
    serialize_bundle(input, has_styles)
}

pub(super) fn folder_bundle(files:Vec<(String,Vec<u8>)>)->Option<(EditedBundle,String,String)>{
    source_bundle(files, "index.html")
}

pub(super) fn source_bundle(files:Vec<(String,Vec<u8>)>, selected:&str)->Option<(EditedBundle,String,String)>{
    let input=Input{files:files.into_iter().map(|(path,data)|InputFile{path,data:STANDARD.encode(data)}).collect()};
    let mut bundle=serialize_bundle(input,false)?;
    let draft=super::sites_bundle::read_editor_draft(&bundle.bytes,&bundle.hash,Some(selected),true)?;
    bundle.has_styles=draft.editable.iter().any(|(path,_)|path=="styles.css");
    let BundleFile::Text(text)=draft.file else{return None;};
    Some((bundle,text,draft.file_sha1?))
}

fn serialize_bundle(mut input: Input, has_styles: bool) -> Option<EditedBundle> {
    input
        .files
        .sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
    let mut files = Vec::with_capacity(input.files.len());
    let mut manifest = Vec::with_capacity(input.files.len());
    let mut total = 0;
    for entry in input.files {
        let data = STANDARD.decode(&entry.data).ok()?;
        let encoded = entry.data;
        total += data.len();
        if total > 25 * 1024 * 1024 {
            return None;
        }
        manifest.push((
            entry.path.clone(),
            data.len(),
            format!("{:x}", Sha256::digest(&data)),
        ));
        files.push(File {
            mime: mime(&entry.path)?,
            path: entry.path,
            bytes: data.len(),
            sha1: sha1_smol::Sha1::from(&data).digest().to_string(),
            data: encoded,
        });
    }
    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&manifest).ok()?));
    let bytes = serde_json::to_vec(&Bundle {
        files,
        hash: hash.clone(),
        total_bytes: total,
    })
    .ok()?;
    Some(EditedBundle {
        hash,
        bytes,
        has_styles,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Library {
    version: u32,
    active_id: Value,
    team_id: Value,
    sites: Vec<Box<RawValue>>,
}

// Preserve unrelated JSON values verbatim, especially metadata we do not own.
// Ordinary offline editing leaves canonical links untouched. Defer unusual
// legacy URL normalization to the original writer and never expose a link.
fn unchanged_url(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(|raw| {
        url::Url::parse(raw).is_ok_and(|u| {
            u.scheme() == "https" && u.has_host() && u.username().is_empty()
                && u.password().is_none() && u.as_str() == raw
        })
    })
}

pub(super) fn edit_library(
    bytes: &[u8],
    id: &str,
    old_hash: &str,
    hash: &str,
    now: &str,
) -> Option<(Vec<u8>, Value)> {
    update_draft(bytes,id,old_hash,hash,now,None)
}
pub(super) fn update_draft(bytes:&[u8],id:&str,old_hash:&str,hash:&str,now:&str,source:Option<&str>)->Option<(Vec<u8>,Value)> {
    super::sites_library::initial_list(Some(bytes))?;
    let mut library: Library = serde_json::from_slice(bytes).ok()?;
    if library.version != 1 || !(library.team_id.is_null() || library.team_id.is_string()) {
        return None;
    }
    let mut selected = None;
    for raw in &mut library.sites {
        let mut record: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get()).ok()?;
        let mut item: BTreeMap<String, Box<RawValue>> =
            serde_json::from_str(record.get("item")?.get()).ok()?;
        if !unchanged_url(&serde_json::from_str(item.get("url")?.get()).ok()?) {
            return None;
        }
        if serde_json::from_str::<String>(item.get("id")?.get()).ok()? != id {
            continue;
        }
        if serde_json::from_str::<String>(item.get("draftHash")?.get()).ok()? != old_hash {
            return None;
        }
        item.insert(
            "draftHash".into(),
            serde_json::value::to_raw_value(hash).ok()?,
        );
        item.insert(
            "updatedAt".into(),
            serde_json::value::to_raw_value(now).ok()?,
        );
        if let Some(source)=source {item.insert("source".into(),serde_json::value::to_raw_value(source).ok()?);}
        let updated = serde_json::value::to_raw_value(&item).ok()?;
        selected = super::sites_library::item(&serde_json::from_str(updated.get()).ok()?);
        record.insert("item".into(), updated);
        *raw = serde_json::value::to_raw_value(&record).ok()?;
    }
    library.active_id = Value::String(id.to_owned());
    let serialized = serde_json::to_vec(&library).ok()?;
    if serialized.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some((serialized, selected?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::Write,
        path::Path,
        process::{Command, Stdio},
    };

    #[test]
    fn site_creation_rejects_short_and_non_boundary_ids() {
        for id in ["short", "1234567🧭"] {
            assert!(add_local_site(None, "Site", id, "now", "starter", "", "hash").is_none());
        }
    }

    #[test]
    fn ordinary_sites_native_text_edit_matches_original_writer() {
        let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let js = r#"import{bundleFromFiles,replaceSiteFile,readSiteFile}from'./src/sites/files.mjs';
const before=bundleFromFiles([{path:'index.html',data:'<h1>Start</h1>'},{path:'assets/😀.css',data:'x{}'},{path:'assets/logo.png',data:Buffer.from([0,255,9])}]);
const updated=replaceSiteFile(before,'assets/😀.css','/* café 🧭 */\nbody { color: red; }');
process.stdout.write(JSON.stringify({before,updated,raw:JSON.stringify(updated),text:readSiteFile(updated,'assets/😀.css')}));"#;
        let output = Command::new("node")
            .args(["--input-type=module", "-e", js])
            .current_dir(&package)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let sample: Value = serde_json::from_slice(&output.stdout).unwrap();
        let before = serde_json::to_vec(&sample["before"]).unwrap();
        let original = sample["before"]["hash"].as_str().unwrap();
        let replacement = sample["text"].as_str().unwrap();
        let result = edit_bundle(&before, original, "assets/😀.css", replacement).unwrap();
        let decoded: Value = serde_json::from_slice(&result.bytes).unwrap();
        assert_eq!(decoded, sample["updated"]);
        assert_eq!(
            result.bytes.as_slice(),
            sample["raw"].as_str().unwrap().as_bytes()
        );
        assert_eq!(result.hash, sample["updated"]["hash"]);
        assert!(edit_bundle(&before, original, "assets/logo.png", "x").is_none());
        assert!(edit_bundle(&before, original, "assets/😀.css", "\u{feff}text").is_none());
        let id = "65715566-87f3-4f68-945b-580e0b2866f9";
        let version_id = "4057fa9f-1159-4ea4-83b5-7de1da93313b";
        let library = json!({"version":1,"activeId":null,"teamId":null,"sites":[{
            "item":{"id":id,"description":"","title":"Saved","slug":"saved-demo","url":null,"draftHash":original,"updatedAt":"2026-01-01T00:00:00.000Z"},
            "versions":[{"id":version_id,"number":1,"hash":original,"status":"saved"}],"pending":null,"remote":null,"custom":[false,"preserved"]
        }]});
        let (bytes, item) = edit_library(
            &serde_json::to_vec(&library).unwrap(),
            id,
            original,
            &result.hash,
            "2026-01-02T00:00:00.000Z",
        )
        .unwrap();
        let check = r#"import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import * as sites from './src/sites/index.mjs';
import { readSiteFile } from './src/sites/files.mjs';

let input = '';
process.stdin.setEncoding('utf8');
for await (const chunk of process.stdin) input += chunk;
const { before, beforeBundle, library, bundle, raw, id, version, original, text } = JSON.parse(input);
const file = 'assets/😀.css';
let record;
if (typeof sites.readSavedSites === 'function') {
    record = sites.readSavedSites(library).get(id);
} else {
    // The public Sites service parses the manifest inside createSitesService.
    // Run its original saveFile handler, then reopen the native postimage.
    const dataDir = await mkdtemp(path.join(await realpath(tmpdir()), 'musebench-sites-edit-'));
    try {
        const manifest = path.join(dataDir, 'library.json');
        const bundles = path.join(dataDir, 'bundles');
        const bundlePath = hash => path.join(bundles, `${id}-${hash}.json`);
        await mkdir(bundles);
        await writeFile(manifest, JSON.stringify({ ...before, activeId: id }));
        await writeFile(bundlePath(original), JSON.stringify(beforeBundle));
        const writer = await sites.createSitesService({ dataDir });
        let saved;
        try {
            assert.equal(writer.getState().error, null);
            saved = await writer.dispatch({ type: 'saveFile', path: file, text });
            assert.equal(saved.error, null);
        } finally {
            await writer.close();
        }
        const written = JSON.parse(await readFile(manifest, 'utf8'));
        assert.equal(written.sites[0].item.updatedAt, saved.site.updatedAt);
        assert.equal(new Date(saved.site.updatedAt).toISOString(), saved.site.updatedAt);
        // The original writer uses its clock, while Rust receives a fixed time.
        written.sites[0].item.updatedAt = '2026-01-02T00:00:00.000Z';
        assert.deepEqual(library, written);
        assert.equal(await readFile(bundlePath(bundle.hash), 'utf8'), raw);

        await writeFile(manifest, JSON.stringify(library));
        await writeFile(bundlePath(bundle.hash), raw);
        const reopened = await sites.createSitesService({ dataDir });
        try {
            const state = reopened.getState();
            assert.equal(state.error, null);
            assert.equal(state.activeId, id);
            assert.deepEqual(state.site, written.sites[0].item);
            assert.deepEqual(state.versions, written.sites[0].versions);
            assert.equal((await reopened.readFile(file)).text, text);
            assert.equal(JSON.stringify(await reopened.getBundle(id, bundle.hash)), raw);
        } finally {
            await reopened.close();
        }
        record = written.sites[0];
    } finally {
        await rm(dataDir, { recursive: true, force: true });
    }
}
assert.equal(library.activeId, id);
assert.equal(record.item.draftHash, bundle.hash);
assert.equal(record.item.updatedAt, '2026-01-02T00:00:00.000Z');
assert.equal(record.versions[0].id, version);
assert.equal(record.versions[0].hash, original);
assert.deepEqual(record.custom, [false, 'preserved']);
assert.equal(readSiteFile(bundle, file), text);"#;
        let mut child = Command::new("node")
            .args(["--input-type=module", "-e", check])
            .current_dir(package)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let payload = json!({
            "before": library,
            "beforeBundle": sample["before"],
            "library": serde_json::from_slice::<Value>(&bytes).unwrap(),
            "bundle": decoded,
            "raw": String::from_utf8(result.bytes).unwrap(),
            "id": id,
            "version": version_id,
            "original": original,
            "text": replacement,
        });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&payload).unwrap())
            .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(item["draftHash"], result.hash);
    }
}

pub(super) fn native_id() -> Option<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn editable_library(bytes: Option<&[u8]>) -> Option<Library> {
    let Some(bytes) = bytes else {
        return Some(Library {
            version: 1,
            active_id: Value::Null,
            team_id: Value::Null,
            sites: vec![],
        });
    };
    super::sites_library::initial_list(Some(bytes))?;
    let lib: Library = serde_json::from_slice(bytes).ok()?;
    if lib.version != 1 || !(lib.team_id.is_null() || lib.team_id.is_string()) {
        return None;
    }
    for row in &lib.sites {
        let row: Value = serde_json::from_str(row.get()).ok()?;
        if !unchanged_url(row["item"].get("url")?) {
            return None;
        }
    }
    Some(lib)
}

pub(super) struct NewSite {
    pub bundle: EditedBundle,
    pub library: Vec<u8>,
    pub item: Value,
    pub html: String,
}
#[cfg(test)]
pub(super) fn create_site(
    existing: Option<&[u8]>,
    template: &str,
    title: &str,
    id: &str,
    now: &str,
) -> Option<NewSite> {
    create_starter(existing, template, title, "", id, now)
}

pub(super) fn create_starter(
    existing: Option<&[u8]>,
    template: &str,
    title: &str,
    description: &str,
    id: &str,
    now: &str,
) -> Option<NewSite> {
    if description.contains('\0') || description.encode_utf16().count() > 2000 {
        return None;
    }
    let html = super::sites_template::html(template, title, description)?;
    if html
        .bytes()
        .any(|ch| matches!(ch,0..=8|11..=12|14..=31|127))
    {
        return None;
    }
    let files = [
        ("index.html", html.as_str()),
        ("styles.css", super::sites_template::CSS),
    ]
    .into_iter()
    .map(|(path, text)| InputFile {
        path: path.to_owned(),
        data: STANDARD.encode(text),
    })
    .collect();
    let bundle = serialize_bundle(Input { files }, true)?;
    let (library,item) = add_local_site(existing, title, id, now, "starter", description, &bundle.hash)?;
    Some(NewSite { bundle,library,item,html })
}

pub(super) fn add_local_site(existing:Option<&[u8]>,title:&str,id:&str,now:&str,source:&str,description:&str,hash:&str)->Option<(Vec<u8>,Value)> {
    if !ordinary_label(title, false) || title.contains('\0') {
        return None;
    }
    let mut lib = editable_library(existing)?;
    if lib.sites.len() >= 50
        || lib.sites.iter().any(|raw| {
            serde_json::from_str::<Value>(raw.get()).is_ok_and(|r| r["item"]["id"] == id)
        })
    {
        return None;
    }
    // ECMAScript lowercases before replacing runs outside ASCII [a-z0-9].
    let lowered = title.to_lowercase();
    let mut slug = lowered
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    slug.truncate(45);
    if slug.is_empty() {
        slug.push_str("my-site");
    }
    slug.push('-');
    slug.push_str(id.get(..8)?);
    let record = serde_json::json!({"item":{"id":id,"title":title,"description":description,"slug":slug,"createdAt":now,"updatedAt":now,"source":source,"draftHash":hash,"liveVersionId":null,"url":null,"remoteId":null,"remoteName":null,"status":"draft"},"versions":[],"remote":null,"pending":null});
    let item = super::sites_library::item(&record["item"])?;
    lib.active_id = serde_json::json!(id);
    lib.sites
        .push(serde_json::value::to_raw_value(&record).ok()?);
    let library = serde_json::to_vec(&lib).ok()?;
    if library.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some((library,item))
}
pub(super) fn trim_label(s:&str)->&str{
    let space = |c: char| matches!(c,'\u{9}'..='\u{d}'|' '|'\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}');
    s.trim_matches(space)
}
fn ordinary_label(s: &str, version: bool) -> bool {
    !s.is_empty()
        && s.encode_utf16().count() <= 160
        && trim_label(s) == s
        && (!version || !s.chars().any(|c| c < ' ' || c == '\u{7f}'))
}
pub(super) fn add_version(
    bytes: &[u8],
    params: &Value,
    version_id: &str,
    now: &str,
    count: usize,
    total: usize,
) -> Option<(Vec<u8>, Value)> {
    let label = params["label"].as_str()?;
    if !ordinary_label(label, true) {
        return None;
    }
    let mut lib = editable_library(Some(bytes))?;
    let mut receipt = None;
    for raw in &mut lib.sites {
        let mut record: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get()).ok()?;
        let mut item: BTreeMap<String, Box<RawValue>> =
            serde_json::from_str(record.get("item")?.get()).ok()?;
        if serde_json::from_str::<Value>(item.get("id")?.get()).ok()? != params["id"] {
            continue;
        }
        if serde_json::from_str::<Value>(item.get("draftHash")?.get()).ok()? != params["draftHash"]
        {
            return None;
        }
        let mut versions: Vec<Box<RawValue>> =
            serde_json::from_str(record.get("versions")?.get()).ok()?;
        let mut rows: Vec<Value> = versions
            .iter()
            .map(|v| {
                serde_json::from_str::<Value>(v.get())
                    .ok()
                    .and_then(|v| super::sites_read::project_version(&v))
            })
            .collect::<Option<_>>()?;
        if rows.len() >= 30
            || rows.iter().any(|v| v["id"] == version_id)
            || rows.last().map_or(&Value::Null, |v| &v["id"]) != &params["expectedLatest"]
            || rows
                .last()
                .is_some_and(|v| v["hash"] == params["draftHash"])
        {
            return None;
        }
        // Retirement preserves existing labels, IDs and ordinal numbers.
        let number = rows.iter().map(|v| v["number"].as_i64().filter(|n| *n > 0))
            .collect::<Option<Vec<_>>>()?.into_iter().max().unwrap_or(0).checked_add(1)?;
        if number > 9_007_199_254_740_991 { return None; }
        let v = serde_json::json!({"id":version_id,"number":number,"label":label,"createdAt":now,"hash":params["draftHash"],"fileCount":count,"bytes":total,"deployId":null,"status":"saved"});
        rows.push(super::sites_read::project_version(&v)?);
        rows.reverse();
        versions.push(serde_json::value::to_raw_value(&v).ok()?);
        item.insert(
            "updatedAt".into(),
            serde_json::value::to_raw_value(now).ok()?,
        );
        let updated = serde_json::value::to_raw_value(&item).ok()?;
        let projected = super::sites_library::item(&serde_json::from_str(updated.get()).ok()?)?;
        record.insert("item".into(), updated);
        record.insert(
            "versions".into(),
            serde_json::value::to_raw_value(&versions).ok()?,
        );
        *raw = serde_json::value::to_raw_value(&record).ok()?;
        receipt = Some(serde_json::json!({"item":projected,"versions":rows}));
    }
    lib.active_id = params["id"].clone();
    let library = serde_json::to_vec(&lib).ok()?;
    if library.len() > 4 * 1024 * 1024 {
        return None;
    }
    let mut result = receipt?;
    result["revision"] = serde_json::json!(format!("{:x}", Sha256::digest(&library)));
    Some((library, result))
}

// Prepare only a library postimage. The caller pins the current and retired
// bundles and publishes this through the ordinary owned index replacement.
pub(super) fn retire_version(
    bytes: &[u8], params: &Value, now: &str,
) -> Option<(Vec<u8>, Value)> {
    let mut lib = editable_library(Some(bytes))?;
    let mut receipt = None;
    for raw in &mut lib.sites {
        let record_value: Value = serde_json::from_str(raw.get()).ok()?;
        let site = &record_value["item"];
        if site["id"] != params["id"] { continue; }
        if receipt.is_some() || site["draftHash"] != params["draftHash"]
            || super::sites_library::unpublished_slug(&record_value).is_none()
            || params["versionHash"] == site["draftHash"]
            || params["versionId"] == site["liveVersionId"]
        { return None; }

        let mut record: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get()).ok()?;
        let mut versions: Vec<Box<RawValue>> = serde_json::from_str(record.get("versions")?.get()).ok()?;
        let mut rows: Vec<Value> = versions.iter().map(|row|
            serde_json::from_str(row.get()).ok()
        ).collect::<Option<_>>()?;
        if !(2..=30).contains(&rows.len()) { return None; }
        // Never retire the most recent recovery version. Also reject ambiguous
        // history identities, rather than deleting a guessed matching row.
        let mut identities = std::collections::HashSet::new();
        for row in &rows {
            let identity = row["id"].as_str()?;
            if identity.len() != 36 || !identity.bytes().enumerate().all(|(i, ch)| {
                if matches!(i, 8 | 13 | 18 | 23) { ch == b'-' }
                else { ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch) }
            }) || !identities.insert(identity.to_owned()) || super::hash(&row["hash"]).is_err()
                || !row["number"].as_i64().is_some_and(|n| (1..=9_007_199_254_740_991).contains(&n))
            { return None; }
            super::sites_read::project_version(row)?;
        }
        if rows.windows(2).any(|pair| pair[0]["number"].as_i64() >= pair[1]["number"].as_i64()) {
            return None;
        }
        let index = rows.iter().position(|row| row["id"] == params["versionId"])?;
        let chosen = &rows[index];
        if index + 1 == rows.len() || chosen["hash"] != params["versionHash"]
            || chosen["status"] != "saved" || chosen.get("deployId") != Some(&Value::Null)
        { return None; }
        let mut item: BTreeMap<String, Box<RawValue>> = serde_json::from_str(record.get("item")?.get()).ok()?;
        item.insert("updatedAt".into(), serde_json::value::to_raw_value(now).ok()?);
        let updated = serde_json::value::to_raw_value(&item).ok()?;
        let projected = super::sites_library::item(&serde_json::from_str(updated.get()).ok()?)?;
        versions.remove(index);
        rows.remove(index);
        let remaining = rows.iter().rev().map(super::sites_read::project_version)
            .collect::<Option<Vec<_>>>()?;
        record.insert("item".into(), updated);
        record.insert("versions".into(), serde_json::value::to_raw_value(&versions).ok()?);
        *raw = serde_json::value::to_raw_value(&record).ok()?;
        receipt = Some(serde_json::json!({"item":projected,"versions":remaining}));
    }
    lib.active_id = params["id"].clone();
    let library = serde_json::to_vec(&lib).ok()?;
    if library.len() > 4 * 1024 * 1024 { return None; }
    let mut result = receipt?;
    result["revision"] = serde_json::json!(format!("{:x}", Sha256::digest(&library)));
    Some((library, result))
}

#[cfg(test)]
#[test]
fn ordinary_sites_native_creation_versions_reopen_in_original_service() {
    use super::sites_read::SitesReadBinding;
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        path::Path,
        process::{Command, Stdio},
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let dir = repo
        .join("artifacts")
        .join(format!("sites-native-template-{}", native_id().unwrap()));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("bundles")).unwrap();
    let title = "A & <demo> \"Café\" 🧭";
    let date = "2026-12-01T00:00:00.000Z";
    let id = native_id().unwrap();
    let original_render = r#"import{starterSite}from'./src/sites/files.mjs';let input='';for await(const chunk of process.stdin)input+=chunk;
const {title,bundles}=JSON.parse(input);for(const [name,bundle] of Object.entries(bundles)){
const expected=starterSite(name,title,'');if(JSON.stringify(expected)!==bundle)throw Error('Original starter bytes differ: '+name);}"#;
    let mut bundles = json!({});
    for template in ["blank", "landing", "portfolio"] {
        let site = create_site(None, template, title, &id, date).unwrap();
        bundles[template] = Value::String(String::from_utf8(site.bundle.bytes).unwrap());
    }
    let mut compare = Command::new("node")
        .current_dir(&repo)
        .args(["--input-type=module", "-e", original_render])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    compare
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&json!({"title":title,"bundles":bundles})).unwrap())
        .unwrap();
    assert!(compare.wait().unwrap().success());
    let mut binding = SitesReadBinding::default();
    let initial = binding.cold_list(None).unwrap();
    let create = json!({"operation":"create","title":title,"template":"portfolio","revision":initial["revision"]});
    let site = create_site(None, "portfolio", title, &id, date).unwrap();
    let revision = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let receipt = json!({"revision":revision(&site.library),"item":site.item,"file":"index.html","text":site.html,"hasStyles":true});
    binding.selected_natively(&create, &receipt, &revision(&site.bundle.bytes));
    let version1 = native_id().unwrap();
    let mut params = json!({"operation":"saveVersion","id":id,"revision":receipt["revision"],"draftHash":site.bundle.hash,"expectedLatest":null,"label":"First"});
    assert!(binding.version_review(&params).is_some());
    let draft = read_draft(&site.bundle.bytes, &site.bundle.hash, None).unwrap();
    let (first, versions) = add_version(
        &site.library,
        &params,
        &version1,
        date,
        draft.count,
        draft.total,
    )
    .unwrap();
    binding.version_saved(&params, &versions);
    assert_eq!(
        binding.pending_review().unwrap()["selection"]["file"],
        "index.html"
    );
    let new_text = "<main>Café 🧭 updated</main>";
    let request = json!({"operation":"save","id":id,"revision":versions["revision"],"draftHash":site.bundle.hash,"text":new_text});
    assert!(binding.cold_edit_review(&request).is_some());
    let edit = edit_bundle(
        &site.bundle.bytes,
        &site.bundle.hash,
        "index.html",
        new_text,
    )
    .unwrap();
    let (changed, item) = edit_library(&first, &id, &site.bundle.hash, &edit.hash, date).unwrap();
    let receipt = json!({"revision":revision(&changed),"item":item,"file":"index.html","text":new_text,"hasStyles":true});
    binding.selected_natively(&request, &receipt, &revision(&edit.bytes));
    params["revision"] = receipt["revision"].clone();
    params["draftHash"] = json!(edit.hash);
    params["label"] = json!("Second");
    let version2 = native_id().unwrap();
    let draft = read_draft(&edit.bytes, &edit.hash, None).unwrap();
    assert!(add_version(&changed, &params, &version2, date, draft.count, draft.total).is_none());
    params["expectedLatest"] = json!(version1);
    let (second, versions) =
        add_version(&changed, &params, &version2, date, draft.count, draft.total).unwrap();
    binding.version_saved(&params, &versions);
    assert_eq!(versions["versions"][0]["id"], version2);
    assert_eq!(versions["versions"][1]["id"], version1);
    assert_eq!(
        binding.pending_review().unwrap()["selection"]["bundleRevision"],
        revision(&edit.bytes)
    );
    assert_eq!(
        binding.pending_review().unwrap()["revision"],
        versions["revision"]
    );
    let publish = |hash: &str, data: &[u8]| {
        fs::write(dir.join("bundles").join(format!("{id}-{hash}.json")), data).unwrap()
    };
    publish(&site.bundle.hash, &site.bundle.bytes);
    publish(&edit.hash, &edit.bytes);
    fs::write(dir.join("library.json"), second).unwrap();
    let inspect = r#"import assert from'node:assert/strict';import{createSitesService}from'./src/sites/index.mjs';
import {realpath} from 'node:fs/promises';
const[fixture,id,first,second,text]=process.argv.slice(1),s=await createSitesService({dataDir:await realpath(fixture)});try{
const state=s.getState();assert.equal(state.error,null);assert.equal(state.activeId,id);assert.deepEqual(state.versions.map(v=>v.id),[second,first]);
assert.equal((await s.readFile('index.html')).text,text);assert.equal(state.versions[0].hash,state.site.draftHash);
assert.equal(state.versions[1].label,'First');assert.equal(state.versions[0].label,'Second');
assert.equal(state.site.slug,'a-demo-caf-'+id.slice(0,8));
}finally{await s.close();}"#;
    assert!(Command::new("node")
        .args(["--input-type=module", "-e", inspect])
        .arg(&dir)
        .args([&id, &version1, &version2, new_text])
        .current_dir(repo)
        .status()
        .unwrap()
        .success());
}
