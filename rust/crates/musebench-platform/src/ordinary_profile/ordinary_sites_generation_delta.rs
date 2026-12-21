// Metadata-only preview of one confirmed local Sites bundle replacement.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const MAX_FILES: usize = 200;
const MAX_BYTES: usize = 25 * 1024 * 1024;
const MAX_FILE: usize = 5 * 1024 * 1024;
const PREVIEW_ROWS: usize = 40;
const PREVIEW_PATH_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SitesGenerationFileChange {
    pub path: String,
    pub before_bytes: Option<usize>,
    pub after_bytes: Option<usize>,
    pub before_sha256: Option<String>,
    pub after_sha256: Option<String>,
}
impl SitesGenerationFileChange {
    pub fn status(&self) -> &'static str {
        match (self.before_bytes, self.after_bytes) {
            (None, Some(_)) => "Added",
            (Some(_), None) => "Removed",
            _ => "Changed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SitesGenerationDelta {
    pub site_id: String,
    pub prompt_id: String,
    pub before_hash: String,
    pub after_hash: String,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub rows: Vec<SitesGenerationFileChange>,
}

fn hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn describe(files: &[(String, Vec<u8>)]) -> Option<(String, BTreeMap<&str, (usize, String)>)> {
    if files.is_empty() || files.len() > MAX_FILES { return None; }
    let mut descriptors = BTreeMap::new();
    let mut paths = BTreeSet::new();
    let mut total = 0usize;
    for (path, bytes) in files {
        let text = crate::hosting::static_public_file_kind(path)?;
        total = total.checked_add(bytes.len())?;
        if bytes.len() > MAX_FILE || total > MAX_BYTES || !paths.insert(path.to_lowercase())
            || (text && (std::str::from_utf8(bytes).is_err()
                || bytes.iter().any(|&byte| matches!(byte, 0..=8 | 11..=12 | 14..=31 | 127)))) { return None; }
        descriptors.insert(path.as_str(), (bytes.len(), format!("{:x}", Sha256::digest(bytes))));
    }
    if !descriptors.contains_key("index.html") || paths.iter().any(|path|
        path.match_indices('/').any(|(offset, _)| paths.contains(&path[..offset]))) { return None; }
    let mut canonical: Vec<_> = descriptors.iter().map(|(path, (bytes, digest))| (*path, *bytes, digest)).collect();
    canonical.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&canonical).ok()?));
    Some((digest, descriptors))
}

impl SitesGenerationDelta {
    /// Observe the exact captured input and collected output bytes. Publication
    /// must independently confirm `after_hash` before retaining this preview.
    pub fn capture(site_id: &str, prompt_id: &str, before: &[(String, Vec<u8>)], after: &[(String, Vec<u8>)]) -> Option<Self> {
        let (before_hash, before) = describe(before)?;
        let (after_hash, after) = describe(after)?;
        let mut paths: Vec<_> = before.keys().chain(after.keys()).copied().collect::<BTreeSet<_>>().into_iter().collect();
        paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut delta = Self { site_id:site_id.into(), prompt_id:prompt_id.into(), before_hash, after_hash,
            added:0, removed:0, changed:0, unchanged:0, rows:Vec::new() };
        let mut path_bytes = 0;
        for path in paths {
            let (a,b) = (before.get(path),after.get(path));
            match (a,b) {
                (None,Some(_)) => delta.added += 1,
                (Some(_),None) => delta.removed += 1,
                (Some(a),Some(b)) if a == b => { delta.unchanged += 1; continue; }
                (Some(_),Some(_)) => delta.changed += 1,
                _ => return None,
            }
            if delta.rows.len() == PREVIEW_ROWS || path_bytes + path.len() > PREVIEW_PATH_BYTES { continue; }
            path_bytes += path.len();
            delta.rows.push(SitesGenerationFileChange { path:path.into(), before_bytes:a.map(|v|v.0), after_bytes:b.map(|v|v.0),
                before_sha256:a.map(|v|v.1.clone()), after_sha256:b.map(|v|v.1.clone()) });
        }
        delta.valid_for(site_id,prompt_id).then_some(delta)
    }

    pub fn valid_for(&self, site_id: &str, prompt_id: &str) -> bool {
        if self.site_id != site_id || self.prompt_id != prompt_id || !work_item_uuid(site_id) || !work_item_uuid(prompt_id)
            || !hash(&self.before_hash) || !hash(&self.after_hash) || self.rows.len() > PREVIEW_ROWS
            || [self.added,self.removed,self.changed,self.unchanged].into_iter().any(|n|n>MAX_FILES)
            || !(1..=MAX_FILES).contains(&(self.removed+self.changed+self.unchanged))
            || !(1..=MAX_FILES).contains(&(self.added+self.changed+self.unchanged))
            || (self.before_hash == self.after_hash) != (self.added+self.removed+self.changed==0)
            || self.rows.is_empty() != (self.added+self.removed+self.changed==0)
            || self.rows.iter().map(|row|row.path.len()).sum::<usize>() > PREVIEW_PATH_BYTES
            || !self.rows.windows(2).all(|pair|pair[0].path.encode_utf16().cmp(pair[1].path.encode_utf16()).is_lt()) { return false; }
        let mut counts = [0usize;3];
        for row in &self.rows {
            if crate::hosting::static_public_file_kind(&row.path).is_none()
                || row.before_bytes.is_some() != row.before_sha256.is_some()
                || row.after_bytes.is_some() != row.after_sha256.is_some()
                || row.before_bytes.is_none() && row.after_bytes.is_none()
                || row.before_sha256 == row.after_sha256
                || row.before_bytes.iter().chain(&row.after_bytes).any(|&bytes|bytes>MAX_FILE)
                || row.before_sha256.iter().chain(&row.after_sha256).any(|digest|!hash(digest)) { return false; }
            counts[if row.before_bytes.is_none(){0}else if row.after_bytes.is_none(){1}else{2}] += 1;
        }
        counts[0] <= self.added && counts[1] <= self.removed && counts[2] <= self.changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE:&str="aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const PROMPT:&str="bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    #[test]
    fn sites_generation_delta_records_metadata_without_source_text() {
        let before=vec![("index.html".into(),b"old secret fixture".to_vec()),("old.css".into(),b"a{}".to_vec()),("same.png".into(),vec![1])];
        let after=vec![("index.html".into(),b"new secret fixture".to_vec()),("new.css".into(),b"b{}".to_vec()),("same.png".into(),vec![1])];
        let delta=SitesGenerationDelta::capture(SITE,PROMPT,&before,&after).unwrap();
        assert_eq!((delta.added,delta.removed,delta.changed,delta.unchanged),(1,1,1,1));
        assert_eq!(delta.rows.iter().map(|row|row.status()).collect::<Vec<_>>(),vec!["Changed","Added","Removed"]);
        assert!(!serde_json::to_string(&delta).unwrap().contains("secret fixture"));
        assert!(!delta.valid_for(SITE,SITE));
        let same=SitesGenerationDelta::capture(SITE,PROMPT,&before,&before).unwrap();
        assert_eq!(same.before_hash,same.after_hash);
        assert!(same.rows.is_empty());
    }
}
