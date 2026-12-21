// Bounded first-parent traversal from the checkout's verified current HEAD.
// Commit messages, authors and other metadata never leave this module.
const HISTORY_PAGE: usize = 8;
const HISTORY_LIMIT: usize = 64;

fn history_parents(body: &[u8], deadline: Instant) -> Result<(Option<[u8; 20]>, bool)> {
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    let end = body[..body.len().min(128 * 1024 + 2)]
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .ok_or(Unsupported)?;
    let mut lines = body[..end].split(|b| *b == b'\n');
    let tree = lines
        .next()
        .and_then(|line| line.strip_prefix(b"tree "))
        .ok_or(Unsupported)?;
    let tree = std::str::from_utf8(tree).map_err(|_| Unsupported)?;
    comparison_commit_oid(tree)?;
    let mut first = None;
    let mut non_parent_seen = false;
    let mut parents = 0usize;
    let mut unique = BTreeSet::new();
    for line in lines {
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        if let Some(raw) = line.strip_prefix(b"parent ") {
            // Git reads parents immediately after the tree. Never invent a
            // parent from a later arbitrary header that merely has this name.
            if non_parent_seen { return Err(Unsupported); }
            let id = comparison_commit_oid(std::str::from_utf8(raw).map_err(|_| Unsupported)?)?;
            if !unique.insert(id) {
                return Err(Unsupported);
            }
            parents = parents
                .checked_add(1)
                .filter(|n| *n <= 64)
                .ok_or(Unsupported)?;
            if first.is_none() {
                first = Some(id);
            }
        } else {
            if line == b"parent" || line.starts_with(b"tree ") { return Err(Unsupported); }
            non_parent_seen = true;
        }
    }
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    Ok((first, parents > 1))
}

impl Inventory {
    pub(super) fn commit_history(
        &mut self,
        roots: &OrdinarySourceRoots,
        head: &str,
        start: usize,
        deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitHistoryPage> {
        if !self.git
            || !self.index_present
            || self.comparison_index_id.is_none()
            || start >= HISTORY_LIMIT
            || !start.is_multiple_of(HISTORY_PAGE)
            || Instant::now() >= deadline
        {
            return Err(Unsupported);
        }
        let requested = comparison_commit_oid(head)?;
        let common = self
            .common
            .as_ref()
            .ok_or(Unsupported)?
            .try_clone()
            .map_err(|_| Stale)?;
        if self.status_head(&common)? != requested {
            return Err(Stale);
        }
        let objects = self
            .optional(&common, "objects", false)?
            .ok_or(Unsupported)?;
        let mut total = 0;
        let mut snapshots = Vec::new();
        let mut listings = Vec::new();
        let mut cache = None;
        let mut current = Some(requested);
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        let end = (start + HISTORY_PAGE).min(HISTORY_LIMIT);
        for ordinal in 0..end {
            if Instant::now() >= deadline {
                return Err(Unsupported);
            }
            let Some(oid) = current else {
                break;
            };
            if !seen.insert(oid) {
                return Err(Unsupported);
            }
            let encoded = self.loose_status_object(
                &objects,
                &oid,
                &mut total,
                deadline,
                &mut snapshots,
                &mut listings,
                &mut cache,
            )?;
            let body = status_object_body(&encoded, "commit", &oid)?;
            let (parent, merge) = history_parents(body, deadline)?;
            if parent.is_some_and(|p| seen.contains(&p)) {
                return Err(Unsupported);
            }
            if ordinal >= start {
                rows.push(crate::ordinary_profile::GitHistoryRow {
                    commit: oid.iter().map(|b| format!("{b:02x}")).collect(),
                    parent: parent.map(|p| p.iter().map(|b| format!("{b:02x}")).collect()),
                    merge,
                });
            }
            current = parent;
        }
        if start > 0 && rows.is_empty() {
            return Err(Stale);
        }
        let truncated = end == HISTORY_LIMIT && current.is_some();
        let more = end < HISTORY_LIMIT && current.is_some();
        for (file, bytes) in &snapshots {
            if Instant::now() >= deadline || bounded_bytes(file, bytes.len())? != *bytes {
                return Err(Stale);
            }
        }
        for (dir, entries) in &listings {
            if names(dir, false, deadline)? != *entries {
                return Err(Stale);
            }
        }
        self.holds
            .extend(snapshots.into_iter().map(|(file, _)| file));
        self.holds.extend(listings.into_iter().map(|(dir, _)| dir));
        self.holds.push(objects);
        self.verify_before(roots, deadline)?;
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        Ok(crate::ordinary_profile::GitHistoryPage {
            start,
            rows,
            more,
            truncated,
        })
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn history_parser_returns_first_parent_and_merge_without_messages() {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let body=b"tree 1111111111111111111111111111111111111111\nparent 2222222222222222222222222222222222222222\nparent 3333333333333333333333333333333333333333\nauthor private identity\n\nprivate message parent 4444444444444444444444444444444444444444\n";
    let (first, merge) = history_parents(body, deadline).unwrap();
    assert_eq!(first, Some([0x22; 20]));
    assert!(merge);
    assert_eq!(
        history_parents(
            b"tree 1111111111111111111111111111111111111111\n\nroot",
            deadline
        )
        .unwrap(),
        (None, false)
    );
    assert!(
        history_parents(
            b"tree 1111111111111111111111111111111111111111\nparent short\n\n",
            deadline
        )
        .is_err()
    );
    assert!(history_parents(b"tree 1111111111111111111111111111111111111111\nparent 2222222222222222222222222222222222222222\nparent 2222222222222222222222222222222222222222\n\n",deadline).is_err());
    assert!(history_parents(b"tree 1111111111111111111111111111111111111111\nauthor x\nparent 2222222222222222222222222222222222222222\n\n",deadline).is_err());
    assert!(history_parents(b"tree 1111111111111111111111111111111111111111\nparent\n\n",deadline).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn history_parser_rejects_expired_deadline_and_oversized_header() {
    let expired = Instant::now() - std::time::Duration::from_secs(1);
    let commit = b"tree 1111111111111111111111111111111111111111\nparent 2222222222222222222222222222222222222222\n\n";
    assert!(history_parents(commit, expired).is_err());
    assert!(history_parents(b"tree 1111111111111111111111111111111111111111\n\n", expired).is_err());
    let mut oversized = b"tree 1111111111111111111111111111111111111111\nauthor ".to_vec();
    oversized.extend(std::iter::repeat_n(b'x', 128 * 1024));
    oversized.extend_from_slice(b"\n\n");
    assert!(history_parents(&oversized, Instant::now() + std::time::Duration::from_secs(5)).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn history_parser_enforces_parent_limit_at_boundary() {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let mut body = String::from("tree 1111111111111111111111111111111111111111\n");
    for value in 1..=64 {
        body.push_str(&format!("parent {value:040x}\n"));
    }
    let valid = format!("{body}author synthetic\n\n");
    assert_eq!(history_parents(valid.as_bytes(), deadline).unwrap(), (Some({
        let mut first = [0; 20];
        first[19] = 1;
        first
    }), true));
    body.push_str(&format!("parent {:040x}\n\n", 65));
    assert!(history_parents(body.as_bytes(), deadline).is_err());
}
