//! Qualify the complete immutable Sites graph before detached migration writes.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use std::fmt;

const LIBRARY: &str = "sites/library.json";
const BUNDLES: &str = "sites/bundles/";
const FILE_LIMIT: usize = 5 * 1024 * 1024;
const BUNDLE_LIMIT: usize = 25 * 1024 * 1024;
const MAX_FILES: usize = 200;

// Check duplicate keys at every level before any serde_json Value can
// collapse them. This pass retains keys for the current object only, and
// serde_json's normal recursion bound remains in effect.
struct UniqueKeys;
impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Keys;
        impl<'de> Visitor<'de> for Keys {
            type Value = UniqueKeys;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("JSON without duplicate object keys")
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> { Ok(UniqueKeys) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> std::result::Result<Self::Value, A::Error> {
                while sequence.next_element::<UniqueKeys>()?.is_some() {}
                Ok(UniqueKeys)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                let mut keys = BTreeSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !keys.insert(key) { return Err(A::Error::custom("duplicate Sites JSON member")); }
                    map.next_value::<UniqueKeys>()?;
                }
                Ok(UniqueKeys)
            }
        }
        deserializer.deserialize_any(Keys)
    }
}

pub(super) fn unique_keys(bytes: &[u8]) -> Result<()> {
    serde_json::from_slice::<UniqueKeys>(bytes).map(|_| ()).map_err(|_| INVALID)
}

#[derive(Deserialize)]
struct StoredBundle {
    hash: String,
    #[serde(deserialize_with = "read_files")]
    files: Vec<StoredFile>,
}

#[derive(Deserialize)]
struct StoredFile {
    path: String,
    data: String,
}

fn read_files<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<StoredFile>, D::Error> {
    struct Files;
    impl<'de> Visitor<'de> for Files {
        type Value = Vec<StoredFile>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("up to 200 saved Sites files")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> std::result::Result<Self::Value, A::Error> {
            let mut files = Vec::new();
            while let Some(file) = input.next_element()? {
                if files.len() == MAX_FILES { return Err(A::Error::custom("too many saved Sites files")); }
                files.push(file);
            }
            Ok(files)
        }
    }
    deserializer.deserialize_seq(Files)
}

#[derive(Clone, Copy)]
struct BundleSummary {
    count: usize,
    bytes: usize,
}

fn check_deadline(deadline: Instant) -> Result<()> {
    require(Instant::now() < deadline)
}

fn bundle(bytes: &[u8], expected: &str, deadline: Instant) -> Result<BundleSummary> {
    require(bytes.len() <= 38 * 1024 * 1024)?;
    unique_keys(bytes)?;
    let bundle: StoredBundle = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    require(bundle.hash == expected && !bundle.files.is_empty())?;
    let mut paths = BTreeSet::new();
    let mut manifest = Vec::with_capacity(bundle.files.len());
    let mut total = 0usize;
    for file in bundle.files {
        check_deadline(deadline)?;
        let text = crate::hosting::static_public_file_kind(&file.path).ok_or(INVALID)?;
        require(paths.insert(file.path.to_lowercase()) && file.data.len() <= FILE_LIMIT.div_ceil(3) * 4)?;
        let data = STANDARD.decode(file.data).map_err(|_| INVALID)?;
        total = total.checked_add(data.len()).ok_or(INVALID)?;
        require(data.len() <= FILE_LIMIT && total <= BUNDLE_LIMIT)?;
        if text {
            require(std::str::from_utf8(&data).is_ok()
                && !data.iter().any(|&byte| matches!(byte, 0..=8 | 11..=12 | 14..=31 | 127)))?;
        }
        manifest.push((file.path, data.len(), digest(&data)));
    }
    require(manifest.iter().any(|(path, _, _)| path == "index.html")
        && !paths.iter().any(|path| path.match_indices('/').any(|(offset, _)| paths.contains(&path[..offset]))))?;
    // Match the original JavaScript canonical manifest's UTF-16 comparison.
    manifest.sort_unstable_by(|(left, _, _), (right, _, _)| left.encode_utf16().cmp(right.encode_utf16()));
    let canonical = serde_json::to_vec(&manifest).map_err(|_| INVALID)?;
    require(digest(&canonical) == expected)?;
    check_deadline(deadline)?;
    Ok(BundleSummary { count: manifest.len(), bytes: total })
}

fn label(value: &Value, limit: usize, optional: bool) -> bool {
    value.as_str().is_some_and(|s| s.encode_utf16().count() <= limit && !s.contains('\0')
        && (optional || s.chars().any(|c| !matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'))))
}

fn slug(value: &Value) -> bool {
    value.as_str().is_some_and(|s| (3..=63).contains(&s.len()) && !s.starts_with('-') && !s.ends_with('-')
        && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'))
}

fn referenced_bundle<'a>(bundles: &'a BTreeMap<String, BundleSummary>, site: &str, value: &Value) -> Result<&'a BundleSummary> {
    let key = text(value)?;
    require(hash(key))?;
    bundles.get(&format!("{site}-{key}.json")).ok_or(INVALID)
}

pub(super) fn verify(files: &[MigrationOutputFile], deadline: Instant) -> Result<BTreeSet<String>> {
    let mut bundles = BTreeMap::new();
    let mut library = None;
    for file in files.iter().filter(|f| f.root == "data") {
        check_deadline(deadline)?;
        if file.destination == LIBRARY {
            require(library.replace(file).is_none())?;
        } else if let Some(name) = file.destination.strip_prefix(BUNDLES) {
            let (site, key) = name.strip_suffix(".json").and_then(|stem| stem.rsplit_once('-')).ok_or(INVALID)?;
            require(uuid(site) && hash(key) && !bundles.contains_key(name))?;
            bundles.insert(name.to_owned(), bundle(&file.bytes, key, deadline)?);
        }
    }
    let mut sites = BTreeSet::new();
    let Some(library) = library else { return Ok(sites); };
    require(library.bytes.len() <= 4 * 1024 * 1024)?;
    let library = parse(&library.bytes)?;
    let rows = array(&library["sites"])?;
    // The original Sites service explicitly treats a dangling activeId as
    // no selection on reopen. Preserve a well-formed stale hint; it grants
    // no ownership and cannot satisfy a controller mapping or bundle edge.
    require(library["version"].as_f64() == Some(1.) && rows.len() <= 50
        && (library["activeId"].is_null() || library["activeId"].as_str().is_some_and(uuid)))?;
    for row in rows {
        check_deadline(deadline)?;
        let item = &row["item"];
        let site = text(&item["id"])?;
        let versions = array(&row["versions"])?;
        require(uuid(site) && sites.insert(site.to_owned()) && label(&item["title"], 160, false)
            && label(&item["description"], 2000, true) && slug(&item["slug"])
            && versions.len() <= 30)?;
        // An unresolved remote operation may not become a detached local
        // migration disposition. Original settled remote metadata is retained.
        if !row["pending"].is_null() || item["status"] == "unknown" { return Err(StorageError("UNSUPPORTED")); }
        referenced_bundle(&bundles, site, &item["draftHash"])?;
        let mut ids = BTreeSet::new();
        let mut numbers = BTreeSet::new();
        for version in versions {
            let id = text(&version["id"])?;
            let number = version["number"].as_f64().filter(|n| n.is_finite() && *n >= 1. && n.fract() == 0.).ok_or(INVALID)?;
            require(uuid(id) && ids.insert(id) && numbers.insert(number.to_bits()))?;
            let bundle = referenced_bundle(&bundles, site, &version["hash"])?;
            require(version["fileCount"].is_null() || version["fileCount"].as_f64() == Some(bundle.count as f64))?;
            require(version["bytes"].is_null() || version["bytes"].as_f64() == Some(bundle.bytes as f64))?;
        }
        require(item["liveVersionId"].is_null() || item["liveVersionId"].as_str().is_some_and(|id| ids.contains(id)))?;
    }
    check_deadline(deadline)?;
    Ok(sites)
}

#[cfg(test)]
#[path = "sites_migration_graph_test.rs"]
mod tests;
