// Build canonical Git objects from the exact reviewed index. No filesystem,
// configuration, environment or working tree reads occur in this module.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Objects {
    pub tree: [u8; 20],
    pub commit: [u8; 20],
    pub records: Vec<StageBlob>,
}

fn object(kind: &str, body: &[u8]) -> Result<StageBlob> {
    use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
    if body.len() > 1024 * 1024 {
        return Err(Unsupported);
    }
    let mut raw = format!("{kind} {}\0", body.len()).into_bytes();
    raw.extend_from_slice(body);
    let oid = digest(&SHA1_FOR_LEGACY_USE_ONLY, &raw)
        .as_ref()
        .try_into()
        .map_err(|_| Unsupported)?;
    Ok(StageBlob { raw, oid })
}

pub(super) fn hex(oid: &[u8; 20]) -> String {
    oid.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Default)]
struct Directory<'a> {
    files: BTreeMap<&'a str, (u32, [u8; 20])>,
    children: BTreeMap<&'a str, Directory<'a>>,
}

impl<'a> Directory<'a> {
    fn insert(&mut self, path: &'a str, entry: (u32, [u8; 20])) -> Result<()> {
        let mut dir = self;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if dir.files.contains_key(part) {
                return Err(Unsupported);
            }
            if parts.peek().is_some() {
                dir = dir.children.entry(part).or_default();
            } else if dir.children.contains_key(part) || dir.files.insert(part, entry).is_some() {
                return Err(Unsupported);
            }
        }
        Ok(())
    }

    fn encode(
        self,
        records: &mut Vec<StageBlob>,
        seen: &mut BTreeSet<[u8; 20]>,
    ) -> Result<[u8; 20]> {
        // Git compares a directory as if it ends in '/', so 'a.txt' sorts
        // before directory 'a', which in turn sorts before 'a0'.
        let mut entries = BTreeMap::new();
        for (name, entry) in self.files {
            entries.insert(name.to_owned(), entry);
        }
        for (name, child) in self.children {
            entries.insert(format!("{name}/"), (0o40000, child.encode(records, seen)?));
        }
        let mut body = Vec::new();
        for (key, (mode, oid)) in entries {
            let name = key.strip_suffix('/').unwrap_or(&key);
            body.extend_from_slice(format!("{mode:o} {name}\0").as_bytes());
            body.extend_from_slice(&oid);
        }
        let tree = object("tree", &body)?;
        let oid = tree.oid;
        if seen.insert(oid) {
            if records.len() >= STATUS_FILES {
                return Err(Unsupported);
            }
            records.push(tree);
        } else if !records.iter().any(|r| r.oid == oid && r.raw == tree.raw) {
            return Err(Unsupported);
        }
        Ok(oid)
    }
}

pub(super) fn validate_fields(name: &str, email: &str, message: &str) -> Result<()> {
    let valid = |s: &str| {
        !s.is_empty()
            && s.trim() == s
            && !s.chars().any(char::is_control)
            && !s.contains(['<', '>'])
    };
    if !valid(name)
        || name.len() > 128
        || !valid(email)
        || email.len() > 254
        || !email.is_ascii()
        || email.contains(char::is_whitespace)
        || !email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
        || message.trim().is_empty()
        || message.len() > 16 * 1024
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Unsupported);
    }
    Ok(())
}

pub(super) fn build(
    entries: &IndexEntries,
    parent: &[u8; 20],
    name: &str,
    email: &str,
    message: &str,
    timestamp: u64,
) -> Result<Objects> {
    validate_fields(name, email, message)?;
    if entries.len() > DISCOVERY_ENTRIES
        || comparison_has_aliases(entries.keys())
        || *parent == [0; 20]
        || timestamp > 253_402_300_799
    {
        return Err(Unsupported);
    }
    let mut root = Directory::default();
    for (path, &(mode, oid)) in entries {
        if !matches!(mode, 0o100644 | 0o100755)
            || oid == [0; 20]
            || path.len() > 1024
            || path.split('/').count() > 17
            || !path.split('/').all(comparison_neighbor_component)
        {
            return Err(Unsupported);
        }
        root.insert(path, (mode, oid))?;
    }
    let mut records = Vec::new();
    let tree = root.encode(&mut records, &mut BTreeSet::new())?;
    let identity = format!("{name} <{email}> {timestamp} +0000");
    let newline = if message.ends_with('\n') { "" } else { "\n" };
    let body = format!(
        "tree {}\nparent {}\nauthor {identity}\ncommitter {identity}\n\n{message}{newline}",
        hex(&tree),
        hex(parent)
    );
    let commit = object("commit", body.as_bytes())?;
    let oid = commit.oid;
    records.push(commit);
    Ok(Objects {
        tree,
        commit: oid,
        records,
    })
}
