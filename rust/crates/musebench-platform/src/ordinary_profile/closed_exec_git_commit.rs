mod commit_objects {
    include!("closed_exec_git_commit_objects.rs");
}

impl Inventory {
    /// A commit is computed solely from a freshly pinned full index. Staged
    /// paths are compared against the resolved parent, never the working tree.
    pub(super) fn review_commit(
        &mut self,
        roots: &OrdinarySourceRoots,
        stamp: &EditStamp,
        draft: &crate::ordinary_profile::GitCommitDraft,
        publish: Option<&crate::ordinary_profile::GitCommitReview>,
        object_pins: &mut Vec<std::fs::File>,
        deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitReview> {
        use crate::ordinary_profile::{GitCommitReview, GitStagedChange};
        if self.managed.is_none()
            || !self.conflicts.is_empty()
            || self.comparison_index_id != Some(stamp.index_id)
            || self.index_fingerprint != Some(stamp.index)
            || Instant::now() >= deadline
        {
            return Err(Stale);
        }
        let common = self
            .common
            .as_ref()
            .ok_or(Unsupported)?
            .try_clone()
            .map_err(|_| Stale)?;
        let parent = self.status_head(&common)?;
        let objects = self
            .optional(&common, "objects", false)?
            .ok_or(Unsupported)?;
        let mut total = 0;
        let mut snapshots = Vec::new();
        let mut listings = Vec::new();
        let mut cache = None;
        let commit = self.loose_status_object(
            &objects,
            &parent,
            &mut total,
            deadline,
            &mut snapshots,
            &mut listings,
            &mut cache,
        )?;
        let body = status_object_body(&commit, "commit", &parent)?;
        let first = body.split(|b| *b == b'\n').next().ok_or(Unsupported)?;
        let tree = status_oid(
            std::str::from_utf8(first.strip_prefix(b"tree ").ok_or(Unsupported)?)
                .map_err(|_| Unsupported)?,
        )?;
        let mut prior = IndexEntries::new();
        let mut seen = 0;
        self.status_tree(
            &objects,
            &tree,
            "",
            0,
            &mut prior,
            DISCOVERY_ENTRIES,
            true,
            &mut total,
            &mut seen,
            deadline,
            &mut snapshots,
            &mut listings,
            &mut cache,
        )?;
        let paths: BTreeSet<_> = prior
            .keys()
            .chain(self.index_blobs.keys())
            .cloned()
            .collect();
        if paths.len() > DISCOVERY_ENTRIES || comparison_has_aliases(paths.iter()) {
            return Err(Unsupported);
        }
        let mut changes = Vec::new();
        for path in paths {
            let old = prior.get(&path).copied();
            let staged = self.index_blobs.get(&path).copied();
            if old == staged {
                continue;
            }
            if !path.split('/').all(comparison_component) || changes.len() >= STATUS_FILES {
                return Err(Unsupported);
            }
            // Validate changed blobs by content and ID. No placeholders for
            // absent or unsupported objects are permitted in a commit.
            if let Some((_, oid)) = staged {
                self.comparison_blob(
                    &objects,
                    &oid,
                    &mut total,
                    deadline,
                    &mut snapshots,
                    &mut listings,
                    &mut cache,
                )?;
            }
            changes.push(GitStagedChange {
                path,
                before: old.map(|(mode, id)| (mode, commit_objects::hex(&id))),
                after: staged.map(|(mode, id)| (mode, commit_objects::hex(&id))),
            });
        }
        if changes.is_empty() {
            return Err(Unsupported);
        }
        let plan = commit_objects::build(
            &self.index_blobs,
            &parent,
            &draft.name,
            &draft.email,
            &draft.message,
            draft.timestamp,
        )?;
        if plan.tree == tree {
            return Err(Unsupported);
        }
        for (file, bytes) in snapshots {
            if Instant::now() >= deadline || bounded_bytes(&file, bytes.len())? != bytes {
                return Err(Stale);
            }
            object_pins.push(file);
        }
        for (dir, entries) in listings {
            if names(&dir, false, deadline)? != entries {
                return Err(Stale);
            }
            object_pins.push(dir);
        }
        object_pins.push(objects);
        self.verify_before(roots, deadline)?;
        let mut proof = Sha256::new();
        proof.update(b"managed-commit-v1");
        for (volume, file) in [
            stamp.admin,
            stamp.common,
            stamp.index_id,
            stamp.tip_id,
            stamp.head_id,
            stamp.config_id,
        ] {
            proof.update(volume.to_le_bytes());
            proof.update(file.to_le_bytes());
        }
        for hash in [stamp.index, stamp.tip, stamp.head, stamp.config] {
            proof.update(hash);
        }
        for obj in &plan.records {
            proof.update(Sha256::digest(&obj.raw));
        }
        let review = GitCommitReview {
            branch: stamp.branch.clone(),
            parent: commit_objects::hex(&parent),
            tree: commit_objects::hex(&plan.tree),
            commit: commit_objects::hex(&plan.commit),
            token: proof.finalize().into(),
            changes,
        };
        if let Some(expected) = publish {
            if &review != expected { return Err(Stale); }
            // Unreferenced, content-addressed objects are safe after interruption.
            // The branch remains untouched until all bytes have been verified.
            for object in &plan.records {
                if Instant::now() >= deadline { return Err(Stale); }
                // Newly written objects have exclusive creator handles. Reopen
                // with read sharing so Git can inspect them, compare the exact
                // bytes again, then pin the read handles through ref readback.
                drop(object.publish(&common)?);
                let root = optional_leaf(&common, "objects", false)?.ok_or(Stale)?;
                let hex = commit_objects::hex(&object.oid);
                let (prefix, name) = hex.split_at(2);
                let shard = open_render_directory(&root, prefix, false)?;
                check_directory(&shard)?;
                let file = optional_leaf(&shard, name, true)?.ok_or(Stale)?;
                check_regular(&file, file_identity(&file)?)?;
                let compressed = bounded_bytes(&file, 2 * 1024 * 1024)?;
                if musebench_core::bounded_compression::decode_zlib(&compressed, object.raw.len())
                    .as_deref() != Some(object.raw.as_slice()) {
                    return Err(Stale);
                }
                object_pins.extend([root, shard, file]);
            }
        }
        Ok(review)
    }
}
