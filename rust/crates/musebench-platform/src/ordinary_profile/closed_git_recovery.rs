// Recovery reads the retained snapshot. The former checkout is never a write target.
pub(super) fn valid_archive(row: &Value) -> bool {
    let Some(id) = row["id"].as_str().filter(|s| valid_uuid(s)) else {
        return false;
    };
    matches!(row["status"].as_str(), Some("ready" | "archived"))
        && row["archiveCommit"].as_str().is_some_and(hash)
        && row["archiveRef"]
            .as_str()
            .and_then(|r| r.strip_prefix(&format!("refs/musebench/archives/{id}/")))
            .is_some_and(valid_uuid)
}

// The archive commit is immutable; read its raw direct parents rather than
// following revision expressions supplied by metadata. Legacy records have no
// layer fields, but a v2 commit must not be downgraded by removing them.
pub(super) fn archive_layers(
    row: &Value,
    run: &impl Fn(Step<'_>) -> Result<Vec<u8>>,
) -> Result<Option<(String, String)>> {
    const V2: &[u8] = b"MuseBench retained checkout and index v2";
    fn commit(bytes: &[u8]) -> Result<(Vec<&str>, &[u8])> {
        if bytes.len() > 1024 * 1024 { return Err(Unsupported); }
        let boundary = bytes.windows(2).position(|part| part == b"\n\n").ok_or(Unsupported)?;
        let headers = std::str::from_utf8(&bytes[..boundary]).map_err(|_| Unsupported)?;
        let mut parents = Vec::new();
        for line in headers.split('\n') {
            if let Some(id) = line.strip_prefix("parent ") {
                if !hash(id) { return Err(Unsupported); }
                parents.push(id);
            }
        }
        let message = &bytes[boundary + 2..];
        let subject = message.split(|b| *b == b'\n').next().ok_or(Unsupported)?;
        Ok((parents, subject))
    }
    let archive = row["archiveCommit"].as_str().filter(|id| hash(id)).ok_or(Stale)?;
    let bytes = run(Step::CommitBytes(archive))?;
    let (parents, subject) = commit(&bytes)?;
    match (row.get("archiveBaseCommit"), row.get("archiveIndexCommit")) {
        (None, None) if subject != V2 => Ok(None),
        (Some(base), Some(index)) => {
            let base = base.as_str().filter(|id| hash(id)).ok_or(Stale)?;
            let index = index.as_str().filter(|id| hash(id)).ok_or(Stale)?;
            if subject != V2 || parents.as_slice() != [base, index] { return Err(Stale); }
            let index_bytes = run(Step::CommitBytes(index))?;
            let (index_parents, _) = commit(&index_bytes)?;
            if index_parents.as_slice() != [base] { return Err(Stale); }
            Ok(Some((base.to_owned(), index.to_owned())))
        }
        _ => Err(Stale),
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_layers_rejects_metadata_downgrade_and_wrong_graph() {
    let archive = "a".repeat(40);
    let base = "b".repeat(40);
    let index = "c".repeat(40);
    let row = serde_json::json!({"archiveCommit":archive,"archiveBaseCommit":base,"archiveIndexCommit":index});
    let snapshot = format!("tree {}\nparent {}\nparent {}\nauthor fixture\n\nMuseBench retained checkout and index v2\n", "d".repeat(40),base,index).into_bytes();
    let staged = format!("tree {}\nparent {}\nauthor fixture\n\nindex\n", "e".repeat(40),base).into_bytes();
    let run = |step: Step<'_>| match step {
        Step::CommitBytes(id) if id == archive => Ok(snapshot.clone()),
        Step::CommitBytes(id) if id == index => Ok(staged.clone()),
        _ => Err(Stale),
    };
    assert_eq!(archive_layers(&row, &run).unwrap(), Some((base.clone(), index.clone())));
    let stripped = serde_json::json!({"archiveCommit":archive});
    assert!(archive_layers(&stripped, &run).is_err());
    let swapped = serde_json::json!({"archiveCommit":archive,"archiveBaseCommit":index,"archiveIndexCommit":base});
    assert!(archive_layers(&swapped, &run).is_err());
    let partial = serde_json::json!({"archiveCommit":archive,"archiveBaseCommit":base});
    assert!(archive_layers(&partial, &run).is_err());
    let bad_index = |step: Step<'_>| match step {
        Step::CommitBytes(id) if id == archive => Ok(snapshot.clone()),
        Step::CommitBytes(id) if id == index => Ok(b"tree 0000000000000000000000000000000000000000\n\nindex\n".to_vec()),
        _ => Err(Stale),
    };
    assert!(archive_layers(&row, &bad_index).is_err());
    let legacy = |step: Step<'_>| match step {
        Step::CommitBytes(_) => Ok(b"tree 0000000000000000000000000000000000000000\n\nlegacy\n".to_vec()),
        _ => Err(Stale),
    };
    assert_eq!(archive_layers(&stripped, &legacy).unwrap(), None);
}

fn repository_key(repo: &GitRepository) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(repo.common_path.to_str().ok_or(Unsupported)?.as_bytes())
    ))
}

#[derive(PartialEq, Eq)]
struct RecoveryReview {
    row: Value,
    group: Identity,
    record: Identity,
    digest: [u8; 32],
    checkout_head: Option<String>,
    selected: Option<(Value, String)>,
}

struct RecoveryHold {
    _bucket: File,
    group: File,
    _record: File,
    id: String,
    checkout: Option<managed_checkout::ManagedCheckout>,
    selected: Option<managed_checkout::ManagedCheckout>,
    reference: ArchiveReference,
}

// Resolve the *direct* object name as well as Git's ^{commit} result. A tag or
// symbolic ref that peels to the expected commit is not the recorded archive.
struct ArchiveReference {
    _held: Vec<File>,
    missing_loose: Option<(File, String, bool)>,
}
impl ArchiveReference {
    fn open(repo: &GitRepository, row: &Value) -> Result<Self> {
        let name = row["archiveRef"].as_str().ok_or(Stale)?;
        let commit = row["archiveCommit"].as_str().ok_or(Stale)?;
        let mut held = vec![repo.common.try_clone().map_err(|_| Stale)?];
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            let parent = held.last().ok_or(Stale)?;
            let regular = parts.peek().is_none();
            let Some(file) = optional_leaf(parent, part, regular)? else {
                let missing = (parent.try_clone().map_err(|_| Stale)?, part.to_owned(), regular);
                let packed = optional_leaf(&repo.common, "packed-refs", true)?.ok_or(Stale)?;
                let bytes = bounded_bytes(&packed, 2 * 1024 * 1024)?;
                let rows = std::str::from_utf8(&bytes).map_err(|_| Unsupported)?;
                let mut found = rows.lines().filter_map(|line| line.split_once(' '))
                    .filter(|(_, r)| *r == name);
                if found.next() != Some((commit, name)) || found.next().is_some() {
                    return Err(Stale);
                }
                held.push(packed);
                return Ok(Self { _held: held, missing_loose: Some(missing) });
            };
            if regular && text(bounded_bytes(&file, 128)?)? != commit {
                return Err(Stale);
            }
            held.push(file);
        }
        Ok(Self { _held: held, missing_loose: None })
    }
    fn valid(&self) -> bool {
        self.missing_loose.as_ref().is_none_or(|(dir, leaf, regular)| {
            matches!(optional_leaf(dir, leaf, *regular), Ok(None))
        })
    }
}

impl RecoveryHold {
    fn valid(&self, roots: &OrdinarySourceRoots) -> bool {
        self.reference.valid()
            && self.selected.as_ref().is_none_or(|c| c.verify(roots).is_ok())
            && match &self.checkout {
                Some(c) => c.verify(roots).is_ok(),
                None => matches!(optional_leaf(&self.group, &self.id, false), Ok(None)),
            }
    }

    fn bind(
        roots: &OrdinarySourceRoots,
        repo: &GitRepository,
        project: &Value,
        row: &Value,
        missing: bool,
    ) -> Result<(RecoveryReview, Self)> {
        if !valid_archive(row) || row["sourceRoot"].as_str() != repo.root.to_str() {
            return Err(Stale);
        }
        let active = project["root"].as_str().ok_or(Stale)?;
        let selected = if project["worktree"].is_null() {
            if row["sourceRoot"] != active {
                return Err(Stale);
            }
            None
        } else {
            let proof = managed_checkout::ManagedCheckout::open(roots, active)?;
            if !managed_checkout::registered_project(project, proof.record())
                || proof.record()["sourceRoot"] != row["sourceRoot"]
                || file_identity(&proof.common)? != file_identity(&repo.common)?
            {
                return Err(Stale);
            }
            Some(proof)
        };
        let key = repository_key(repo)?;
        let id = row["id"].as_str().ok_or(Stale)?;
        let location = row["path"].as_str().ok_or(Stale)?;
        // Derive the old location from an admitted profile root, never from a
        // path in the JSON. Also support the original controller's legacy store.
        for root in &roots.handles.directories[..=2] {
            let expected = dos(&root.file)?.join("worktrees").join(&key).join(id);
            if expected.to_str() != Some(location) || expected.starts_with(&repo.root) {
                continue;
            }
            let bucket = optional_leaf(&root.file, "worktrees", false)?.ok_or(Stale)?;
            let group = optional_leaf(&bucket, &key, false)?.ok_or(Stale)?;
            let record = optional_leaf(&group, &format!("{id}.json"), true)?.ok_or(Stale)?;
            let raw = bounded_bytes(&record, 32768)?;
            if dos(&group)?.join(id).to_str() != Some(location)
                || musebench_core::work::source_transfer::parse_unique_json(&raw).as_ref() != Some(row)
            {
                return Err(Stale);
            }
            let checkout = if missing {
                if optional_leaf(&group, id, false)?.is_some() {
                    return Err(Stale);
                }
                None
            } else {
                let proof = managed_checkout::ManagedCheckout::open(roots, location)?;
                if proof.record() != row || file_identity(&proof.common)? != file_identity(&repo.common)? {
                    return Err(Stale);
                }
                Some(proof)
            };
            let review = RecoveryReview {
                row: row.clone(),
                group: file_identity(&group)?,
                record: file_identity(&record)?,
                digest: Sha256::digest(&raw).into(),
                checkout_head: checkout.as_ref().map(|c| c.head.clone()),
                selected: selected.as_ref().map(|c| (c.record().clone(), c.head.clone())),
            };
            let hold = Self {
                _bucket: bucket,
                group,
                _record: record,
                id: id.to_owned(),
                checkout,
                selected,
                reference: ArchiveReference::open(repo, row)?,
            };
            return Ok((review, hold));
        }
        Err(Stale)
    }
}
