use base64::{Engine, engine::general_purpose::STANDARD};
use icu_normalizer::ComposingNormalizer;
use serde::{
    Deserialize, Deserializer,
    de::{Error, SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fmt};

const MAX_FILES: usize = 200;
pub(super) const FILE_LIMIT: usize = 5 * 1024 * 1024;
const BUNDLE_LIMIT: usize = 25 * 1024 * 1024;
// Match the stored bundle owner's limit before deserializing any strings.
const SERIALIZED_LIMIT: usize = 38 * 1024 * 1024;
const SOURCE_LIMIT: usize = 64 * 1024;

#[derive(Deserialize)]
struct StoredBundle {
    #[serde(deserialize_with = "read_files")]
    files: Vec<StoredFile>,
}

#[derive(Deserialize)]
struct StoredFile {
    path: String,
    data: String,
}

fn read_files<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<StoredFile>, D::Error> {
    struct Files;
    impl<'de> Visitor<'de> for Files {
        type Value = Vec<StoredFile>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("up to 200 saved site files")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut files = Vec::new();
            while let Some(file) = input.next_element()? {
                if files.len() == MAX_FILES {
                    return Err(A::Error::custom("too many saved site files"));
                }
                files.push(file);
            }
            Ok(files)
        }
    }
    deserializer.deserialize_seq(Files)
}

#[derive(PartialEq, Eq)]
enum FileKind {
    Text,
    Binary,
}

fn blocked_component(part: &str) -> bool {
    if part.is_empty()
        || part.starts_with('.')
        || part.ends_with(['.', ' '])
        || part.encode_utf16().count() > 255
    {
        return true;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reserved_port = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"))
        .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'1'..=b'9']));
    reserved_port
        || matches!(
            stem.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "src"
                | "source"
                | "sources"
                | "node_modules"
                | "vendor"
                | "private"
                | "secret"
                | "secrets"
                | "credential"
                | "credentials"
                | "config"
                | "configuration"
                | "package"
                | "package-lock"
                | "npm-shrinkwrap"
                | "yarn"
                | "pnpm-lock"
                | "bun"
                | "tsconfig"
                | "jsconfig"
                | "netlify"
                | "vercel"
                | "wrangler"
                | "firebase"
                | "dockerfile"
                | "docker-compose"
                | "id_rsa"
                | "id_ed25519"
                | "authorized_keys"
                | "known_hosts"
        )
}

fn public_path(path:&str)->bool {
    !(path.encode_utf16().count() > 512
        || !ComposingNormalizer::new_nfc().is_normalized(path)
        || path
            .chars()
            .any(|ch| ch.is_ascii_control() || "\\:%?#<>\"|*".contains(ch))
        || path.split('/').count() > 16
        || path.split('/').any(blocked_component))
}
pub(super) fn admits_entry(path:&str,directory:bool)->bool{
    if directory {public_path(path)}else{file_kind(path).is_some()}
}
pub(super) fn asset_path(path: &str) -> bool {
    file_kind(path) == Some(FileKind::Binary)
}
pub(super) fn editable_path(path: &str) -> bool {
    file_kind(path) == Some(FileKind::Text)
}
fn file_kind(path: &str) -> Option<FileKind> {
    if !public_path(path) {
        return None;
    }
    let (_, extension) = path.rsplit('/').next()?.rsplit_once('.')?;
    match extension.to_lowercase().as_str() {
        "html" | "htm" | "css" | "js" | "mjs" | "json" | "svg" | "txt" | "xml" | "webmanifest" => {
            Some(FileKind::Text)
        }
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" | "avif" | "woff" | "woff2" | "ttf"
        | "otf" => Some(FileKind::Binary),
        _ => None,
    }
}

pub(super) enum BundleFile {
    Missing,
    Oversized,
    Text(String),
}

pub(super) struct DraftBundle {
    pub file: BundleFile,
    pub file_sha1:Option<String>,
    pub editable: Vec<(String, usize)>,
    pub count: usize,
    pub total: usize,
}

/// Rebuild the source's canonical manifest entirely from public paths and decoded
/// bytes. The stored bundle hash, lengths, MIME types and checksums are advisory.
pub(super) fn read_version(bytes: &[u8], expected: &str, wanted: &str) -> Option<BundleFile> {
    match read_draft(bytes, expected, Some(wanted))?.file {
        BundleFile::Oversized => None,
        file => Some(file),
    }
}

pub(super) fn read_draft(
    bytes: &[u8],
    expected: &str,
    wanted: Option<&str>,
) -> Option<DraftBundle> {
    read_editor_draft(bytes,expected,wanted,false)
}

pub(super) fn read_editor_draft(bytes:&[u8],expected:&str,wanted:Option<&str>,local:bool)->Option<DraftBundle>{
    scan_draft_limited(bytes,expected,wanted,if local{FILE_LIMIT}else{SOURCE_LIMIT},|_,_,_|Some(()))
}
pub(super) fn scan_draft(
    bytes: &[u8],
    expected: &str,
    wanted: Option<&str>,
    resource: impl FnMut(&str, &[u8], &str) -> Option<()>,
) -> Option<DraftBundle> {
    scan_draft_limited(bytes,expected,wanted,SOURCE_LIMIT,resource)
}
pub(super) fn scan_editor(
    bytes: &[u8],
    expected: &str,
    wanted: Option<&str>,
    resource: impl FnMut(&str, &[u8], &str) -> Option<()>,
) -> Option<DraftBundle> {
    scan_draft_limited(bytes, expected, wanted, FILE_LIMIT, resource)
}
fn scan_draft_limited(bytes:&[u8],expected:&str,wanted:Option<&str>,limit:usize,mut resource:impl FnMut(&str,&[u8],&str)->Option<()>)->Option<DraftBundle>{

    if bytes.len() > SERIALIZED_LIMIT || wanted.is_some_and(|path| file_kind(path) != Some(FileKind::Text)) {
        return None;
    }
    let bundle: StoredBundle = serde_json::from_slice(bytes).ok()?;
    let mut paths = HashSet::with_capacity(bundle.files.len());
    let mut manifest = Vec::with_capacity(bundle.files.len());
    let mut total = 0;
    let mut selected = BundleFile::Missing;
    let mut file_sha1=None;
    let mut editable = Vec::new();
    for entry in bundle.files {
        let kind = file_kind(&entry.path)?;
        if !paths.insert(entry.path.to_lowercase()) || entry.data.len() > FILE_LIMIT.div_ceil(3) * 4
        {
            return None;
        }
        // STANDARD requires canonical padding and rejects nonzero trailing bits.
        let data = STANDARD.decode(entry.data).ok()?;
        total += data.len();
        if data.len() > FILE_LIMIT || total > BUNDLE_LIMIT {
            return None;
        }
        if kind == FileKind::Text {
            let text = std::str::from_utf8(&data).ok()?;
            if text
                .bytes()
                .any(|ch| matches!(ch, 0..=8 | 11..=12 | 14..=31 | 127))
            {
                return None;
            }
            if data.len() <= limit {
                editable.push((entry.path.clone(), data.len()));
            }
            if Some(entry.path.as_str()) == wanted {
                file_sha1=Some(sha1_smol::Sha1::from(data.as_slice()).digest().to_string());
                selected = if data.len() > limit {
                    BundleFile::Oversized
                } else {
                    BundleFile::Text(text.strip_prefix('\u{feff}').unwrap_or(text).to_owned())
                };
            }
        }
        let digest = format!("{:x}", Sha256::digest(&data));
        resource(&entry.path, &data, &digest)?;
        manifest.push((entry.path, data.len(), digest));
    }
    if !manifest.iter().any(|(path, _, _)| path == "index.html")
        || paths.iter().any(|path| {
            path.match_indices('/')
                .any(|(index, _)| paths.contains(&path[..index]))
        })
    {
        return None;
    }
    // ECMAScript relational string comparison orders UTF-16 code units.
    manifest.sort_unstable_by(|(left, _, _), (right, _, _)| {
        left.encode_utf16().cmp(right.encode_utf16())
    });
    let canonical = serde_json::to_vec(&manifest).ok()?;
    editable
        .sort_unstable_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
    (format!("{:x}", Sha256::digest(canonical)) == expected).then_some(DraftBundle {
        file: selected,
        file_sha1,
        count:manifest.len(),
        total,
        editable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn encoded_fixture(files: &[(String, Vec<u8>)]) -> (Vec<u8>, String) {
        let mut manifest: Vec<_> = files.iter().map(|(path, data)| {
            (path, data.len(), format!("{:x}", Sha256::digest(data)))
        }).collect();
        manifest.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
        let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&manifest).unwrap()));
        let entries: Vec<_> = files.iter().map(|(path, data)| {
            json!({"path":path,"data":STANDARD.encode(data)})
        }).collect();
        (serde_json::to_vec(&json!({"files":entries})).unwrap(), hash)
    }

    #[::core::prelude::v1::test]
    fn ordinary_sites_bundle_limits_and_unicode_match_canonical_manifest() {
        let mut files = vec![
            ("index.html".into(), b"ok".to_vec()),
            ("assets/🧭 café.png".into(), vec![0, 255, 17, 128]),
            ("assets/\u{e000}.png".into(), vec![1]),
        ];
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, Some("index.html"), true).is_some());
        for path in ["INDEX.html", "assets/🧭 cafe\u{301}.png", "index.html/nested.css"] {
            files.push((path.into(), vec![]));
            let (bytes, hash) = encoded_fixture(&files);
            assert!(read_editor_draft(&bytes, &hash, None, true).is_none(), "{path}");
            files.pop();
        }
        let mut files = vec![("index.html".into(), vec![])];
        for i in 0..199 {
            files.push((format!("a{i}.png"), vec![]));
        }
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, None, true).is_some());
        files.push(("extra.png".into(), vec![]));
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, None, true).is_none());
        drop(bytes);

        let mut files = vec![("index.html".into(), vec![])];
        for i in 0..5 {
            files.push((format!("a{i}.png"), vec![0; FILE_LIMIT]));
        }
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, None, true).is_some());
        drop(bytes);
        files.push(("extra.png".into(), vec![1]));
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, None, true).is_none());
        drop(bytes);
        files.truncate(2);
        files[1].1.push(1);
        let (bytes, hash) = encoded_fixture(&files);
        assert!(read_editor_draft(&bytes, &hash, None, true).is_none());
    }

    #[test]
    fn ordinary_sites_bundle_rejects_collisions_and_oversized_serialized_input() {
        let hash = |paths: &[&str]| {
            let digest = format!("{:x}", Sha256::digest([]));
            let mut manifest: Vec<_> = paths.iter().map(|path| (*path, 0usize, digest.clone())).collect();
            manifest.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            format!("{:x}", Sha256::digest(serde_json::to_vec(&manifest).unwrap()))
        };
        for paths in [
            vec!["index.html", "a.css", "A.css"],
            vec!["index.html", "a.css", "a.css/nested.css"],
            vec!["index.html", "cafe\u{301}.css"],
        ] {
            let expected = hash(&paths);
            let files: Vec<_> = paths.into_iter().map(|path| json!({"path":path,"data":""})).collect();
            let bytes = serde_json::to_vec(&json!({"files":files})).unwrap();
            assert!(read_draft(&bytes, &expected, None).is_none());
        }
        let expected = hash(&["index.html"]);
        let mut bytes = serde_json::to_vec(&json!({"files":[{"path":"index.html","data":""}]})).unwrap();
        assert!(read_draft(&bytes, &expected, None).is_some());
        bytes.resize(SERIALIZED_LIMIT + 1, b' ');
        assert!(read_draft(&bytes, &expected, None).is_none());
    }

    #[test]
    fn ordinary_sites_version_bundle_matches_source_digest_and_text_decoder() {
        // Produced by src/sites/files.mjs bundleFromFiles. UTF-16 and UTF-8
        // order the emoji and private-use paths differently.
        let expected = "894457e8bf04f5217447b75c146d0a295cc0e34052f481d3cbc889ce14e70cb6";
        let mut bundle = json!({"hash":"ignored on disk","files":[
            {"path":"index.html","data":"PHA+Y2Fmw6k8L3A+"},
            {"path":"assets/\u{e000}.png","data":"/wAH"},
            {"path":"assets/😀.css","data":"77u/YXt9"}
        ]});
        let bytes = serde_json::to_vec(&bundle).unwrap();
        assert!(
            matches!(read_version(&bytes, expected, "index.html"), Some(BundleFile::Text(text)) if text == "<p>café</p>")
        );
        assert!(
            matches!(read_version(&bytes, expected, "assets/😀.css"), Some(BundleFile::Text(text)) if text == "a{}")
        );
        assert!(matches!(
            read_version(&bytes, expected, "styles.css"),
            Some(BundleFile::Missing)
        ));
        for unsafe_path in [
            "../index.html",
            "private/style.css",
            "COM1.html",
            "cafe\u{301}.css",
            "assets/.secret.js",
            "/a.js",
        ] {
            assert!(file_kind(unsafe_path).is_none(), "{unsafe_path}");
        }
        bundle["files"][0]["data"] = json!("8A==");
        assert!(
            read_version(
                &serde_json::to_vec(&bundle).unwrap(),
                expected,
                "assets/😀.css"
            )
            .is_none()
        );
        assert!(read_version(&bytes, &"0".repeat(64), "styles.css").is_none());
    }
}
