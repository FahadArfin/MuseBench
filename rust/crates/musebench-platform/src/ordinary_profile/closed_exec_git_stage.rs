// A staged working file is the exact reviewed byte sequence. The controlled
// conversion contract uses local core.autocrlf=false, no local filters and
// no applicable repository attributes. User/system Git settings are never
// executed or incorporated. This is equivalent to Git with system attributes
// and configuration disabled and core.attributesFile=NUL. A user's ordinary
// Git invocation can differ when external conversion settings are present.
struct StageBlob {
    raw: Vec<u8>,
    oid: [u8; 20],
}

impl StageBlob {
    fn new(bytes: &[u8]) -> Result<Self> {
        use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
        if bytes.len() > 128 * 1024 { return Err(Unsupported); }
        let mut raw = format!("blob {}\0", bytes.len()).into_bytes();
        raw.extend_from_slice(bytes);
        let oid = digest(&SHA1_FOR_LEGACY_USE_ONLY, &raw)
            .as_ref().try_into().map_err(|_| Unsupported)?;
        Ok(Self { raw, oid })
    }

    // An interrupted stage can leave an unreachable immutable blob, never
    // a reference to partial data. Hold the object through index replacement.
    fn publish(&self, common: &File) -> Result<Vec<File>> {
        let objects = optional_leaf(common, "objects", false)?.ok_or(Stale)?;
        let hex = self.oid.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let (shard, leaf) = hex.split_at(2);
        let dir = match open_render_directory(&objects, shard, false) {
            Ok(dir) => dir,
            Err(ProfileError::MissingEntry) => open_render_directory(&objects, shard, true)?,
            Err(error) => return Err(error.into()),
        };
        check_directory(&dir)?;
        let blob = match optional_leaf(&dir, leaf, true)? {
            Some(existing) => existing,
            None => {
                let encoded = musebench_core::bounded_compression::encode_git_object(&self.raw)
                    .ok_or(Unsupported)?;
                let mut nonce = [0u8; 16];
                getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
                let tmp = format!("tmp_obj_{:032x}", u128::from_le_bytes(nonce));
                let stage = ordinary_pins_transfer::write_pending(&dir, &tmp, &encoded)?;
                ordinary_pins_transfer::retain_created_file(&stage)?;
                if fresh_controller::rename_new(&stage, leaf).is_err() {
                    mark_delete_on_close(&stage).map_err(|_| Unknown)?;
                    return Err(Stale);
                }
                stage.sync_all().map_err(|_| Unknown)?;
                stage
            }
        };
        check_regular(&blob, file_identity(&blob)?)?;
        let actual = bounded_bytes(&blob, 2 * 1024 * 1024)?;
        if musebench_core::bounded_compression::decode_zlib(&actual, self.raw.len()).as_deref()
            != Some(self.raw.as_slice()) {
            return Err(Stale);
        }
        Ok(vec![objects, dir, blob])
    }
}

impl Inventory {
    // Permit sibling publication while denying directory replacement.
    fn object_shard(&mut self, objects: &File, shard: &str) -> Result<Option<File>> {
        match open_render_directory(objects, shard, false) {
            Ok(dir) => { check_directory(&dir)?; Ok(Some(dir)) }
            Err(ProfileError::MissingEntry) => {
                self.absent.push((objects.try_clone().map_err(|_| Stale)?, shard.to_owned(), false));
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    // Check ignore rules at each level before opening any selected content.
    // A child ignore file cannot make an excluded parent traversable.
    fn admit_new_file(&mut self, root: &File, path: &str, deadline: Instant) -> Result<()> {
        if self.managed.is_none() || !self.conflicts.is_empty() || path.split('/').count() > 17 {
            return Err(Unsupported);
        }
        let mut dir = root.try_clone().map_err(|_| Stale)?;
        let mut prefix = String::new();
        let mut parts = path.split('/').peekable();
        while let Some(component) = parts.next() {
            self.check_directory(&dir, &prefix, deadline)?;
            if Instant::now() >= deadline { return Err(Stale); }
            if !prefix.is_empty() { prefix.push('/'); }
            prefix.push_str(component);
            let directory = parts.peek().is_some();
            if !self.include(&prefix, directory)? { return Err(Unsupported); }
            if directory {
                let child = self.optional(&dir, component, false)?.ok_or(Stale)?;
                let expected = format!("{}\\{}", normalized_path(&dir,0)?.trim_end_matches('\\'), component);
                if normalized_path(&child,0)? != expected { return Err(Unsupported); }
                self.holds.push(dir);
                dir = child;
            } else {
                self.holds.push(dir);
                return self.check_stage_attributes(root, path);
            }
        }
        Err(Unsupported)
    }

    fn check_stage_attributes(&mut self, root: &File, path: &str) -> Result<()> {
        // Never approximate local conversion rules or run a clean filter.
        // The local config parser requires an explicit autocrlf=false and
        // rejects unknown core settings and include sections.
        if !self.stage_verbatim || self.stage_filter
            || path.split('/').any(|part| part.eq_ignore_ascii_case(".gitattributes"))
        { return Err(Unsupported); }
        let common = self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_| Stale)?;
        if let Some(info) = self.optional(&common, "info", false)? {
            if self.optional(&info, "attributes", true)?.is_some() { return Err(Unsupported); }
            self.holds.push(info);
        }
        let mut parent = root.try_clone().map_err(|_| Stale)?;
        let mut prefix = String::new();
        for component in path.split('/') {
            let attributes = format!("{prefix}.gitattributes");
            if self.index_blobs.keys().any(|p| p.eq_ignore_ascii_case(&attributes))
                || self.optional(&parent, ".gitattributes", true)?.is_some()
            { return Err(Unsupported); }
            if prefix.len() + component.len() == path.len() { break; }
            let child = self.optional(&parent, component, false)?.ok_or(Stale)?;
            self.holds.push(parent);
            parent = child;
            prefix.push_str(component);
            prefix.push('/');
        }
        self.holds.push(parent);
        Ok(())
    }
}
