include!("closed_code_source_io.rs");
struct Listing {
    dir: File,
    entries: BTreeMap<String, bool>,
    root: bool,
}
pub(super) struct SourceCapture {
    workspace: OrdinaryModelWorkspace,
    review_checkout:Option<exec_turn::ReviewedCheckout>,
    listings: Vec<Listing>,
    files: Vec<File>,
    objects: Option<File>,
    file_bytes: usize,
    inline: usize,
    pub files_json: Value,
    pub revision: String,
    pub scripts: Value,
    pub(super) package_name: Option<String>,
}
impl SourceCapture {
    pub(super) fn review_directory(&self, roots: &OrdinarySourceRoots) -> Option<(u64, u64)> {
        let directory = held_root(roots, &self.workspace).ok()?;
        let identity = file_identity(&directory).ok()?;
        Some((identity.volume, identity.file))
    }

    pub(super) fn open(
        roots: &OrdinarySourceRoots,
        location: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::open_for_navigation(roots,location,deadline,false)
    }
    pub(super) fn open_for_navigation(
        roots:&OrdinarySourceRoots,location:&str,deadline:Instant,review_checkout:bool,
    )->Result<Self>{
        let mut source = Self::observe(roots, location, deadline, review_checkout)?;
        if review_checkout { source.publish(roots, deadline)?; }
        Ok(source)
    }
    pub(super) fn publish(&mut self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        self.review_checkout.as_mut().ok_or(Unsupported)?.publish(roots, deadline)
    }
    pub(super) fn observe(
        roots:&OrdinarySourceRoots,location:&str,deadline:Instant,review_checkout:bool,
    )->Result<Self>{
        Self::observe_scope(roots, location, deadline, review_checkout, false)
    }
    pub(super) fn open_recovered(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant,
    ) -> Result<Self> {
        let mut source = Self::observe_scope(roots, location, deadline, true, true)?;
        source.publish(roots, deadline)?;
        Ok(source)
    }
    fn observe_scope(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant,
        review_checkout: bool, recovered: bool,
    ) -> Result<Self> {
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots, &workspace)?;
        let selected_folder = super::open_folder::remembered(roots, &root, false)?;
        // A registered Git folder can also be selected after the original
        // picker session ends. Require the native tracked-file inventory even
        // then, and keep unreviewed linked worktrees out of the cold reader.
        let use_inventory = review_checkout || selected_folder
            || optional_leaf(&root, ".git", false)?.is_some();
        // A fresh profile or an empty workspace may have no object store yet.
        // Only a reviewed capture may publish missing immutable objects.
        let objects = if use_inventory { None } else {
            optional_leaf(roots.controller_directory(), "source-objects", false)?
        };
        let mut source = Self {
            workspace,
            review_checkout:None,
            listings: Vec::new(),
            files: Vec::new(),
            objects,
            file_bytes: 0,
            inline: 0,
            files_json: json!({}),
            revision: String::new(),
            scripts: json!({}),
            package_name: None,
        };
        if use_inventory {
            let snap = if recovered {
                exec_turn::ReviewedCheckout::recovered_navigation(roots, location, deadline)?
            } else {
                exec_turn::ReviewedCheckout::observe(roots, location, deadline)?
            };
            // Subsequent ordinary reads of a chosen folder must use the same
            // file inventory, but may not add new source objects on their own.
            if !review_checkout && !snap.objects_available() { return Err(Unsupported); }
            let has_manifest = snap.files().as_object().ok_or(Unsupported)?
                .keys().any(|name| name.eq_ignore_ascii_case("package.json"));
            if !recovered || has_manifest {
            match open_relative(&root,"package.json",false,true){
                Ok(file)=>{
                    check_regular(&file,file_identity(&file)?)?;
                    let files = snap.files().as_object().ok_or(Unsupported)?;
                    let mut packages = files.iter().filter(|(name, _)| name.eq_ignore_ascii_case("package.json"));
                    let (_, package) = packages.next().ok_or(Stale)?;
                    if packages.next().is_some() || package["binary"] != false {
                        return Err(Unsupported);
                    }
                    if let Some(text) = package["text"].as_str() {
                        source.read_scripts(text)?;
                    } else {
                        // A large manifest is not inlined. Read the held file
                        // against the observed hash before publishing anything.
                        let hash = package["hash"].as_str().ok_or(Unsupported)?;
                        if package["object"] != hash || hash.len() != 64
                            || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(Unsupported);
                        }
                        let bytes = bounded_bytes(&file, 2 * 1024 * 1024)?;
                        if package["size"].as_u64() != Some(bytes.len() as u64)
                            || format!("{:x}", Sha256::digest(&bytes)) != hash {
                            return Err(Stale);
                        }
                        source.read_scripts(std::str::from_utf8(&bytes).map_err(|_| Unsupported)?)?;
                    }
                    source.files.push(file);
                }
                Err(ProfileError::MissingEntry)=>{}
                Err(e)=>return Err(e.into()),
            }
            }
            source.revision=snap.revision().to_owned();
            source.files_json=snap.files().clone();
            source.review_checkout=Some(snap);
            source.verify(roots,deadline)?;
            return Ok(source);
        }
        source.scan(root, "", 0, deadline)?;
        let mut keys = source
            .files_json
            .as_object()
            .ok_or(Unsupported)?
            .keys()
            .collect::<Vec<_>>();
        keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut h = Sha256::new();
        for k in keys {
            h.update(k.as_bytes());
            h.update([0]);
            h.update(
                source.files_json[k]["hash"]
                    .as_str()
                    .ok_or(Unsupported)?
                    .as_bytes(),
            );
            h.update([0]);
        }
        source.revision = format!("{:x}", h.finalize());
        source.verify(roots, deadline)?;
        Ok(source)
    }
    fn scan(&mut self, parent: File, prefix: &str, depth: usize, deadline: Instant) -> Result<()> {
        if depth > 16 || self.listings.len() + self.files.len() >= 512 {
            return Err(Unsupported);
        }
        let entries = names(&parent, depth == 0, deadline)?;
        for (name, is_dir) in &entries {
            if Instant::now() >= deadline || self.listings.len() + self.files.len() >= 512 {
                return Err(Unsupported);
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if path.len() > 1024 {
                return Err(Unsupported);
            }
            if *is_dir {
                let child = open_relative(&parent, name, false, false)?;
                check_directory(&child)?;
                self.scan(child, &path, depth + 1, deadline)?;
                continue;
            }
            // Ordinary read-only navigation never creates or backfills source
            // objects. The original source owner can capture new/larger files.
            let (held, bytes) = contents(&parent, name, 2 * 1024 * 1024)?;
            self.file_bytes += bytes.len();
            if self.file_bytes > 16 * 1024 * 1024 {
                return Err(Unsupported);
            }
            let hash = format!("{:x}", Sha256::digest(&bytes));
            let text = std::str::from_utf8(&bytes)
                .ok()
                .filter(|s| !s.contains('\0'));
            let mut row = json!({"hash":hash,"size":bytes.len(),"binary":text.is_none()});
            if let Some(text) = text {
                if bytes.len() > 128 * 1024 {
                    return Err(Unsupported);
                }
                self.inline += bytes.len();
                if self.inline > 1024 * 1024 {
                    return Err(Unsupported);
                }
                let (object, prior) =
                    contents(self.objects.as_ref().ok_or(Unsupported)?, &hash, bytes.len()).map_err(|_| Unsupported)?;
                if prior != bytes {
                    return Err(Unsupported);
                }
                self.files.push(object);
                row["object"] = json!(hash);
                row["text"] = json!(text);
                if path.eq_ignore_ascii_case("package.json") {
                    self.read_scripts(text)?;
                }
            } else {
                if path.eq_ignore_ascii_case("package.json") {
                    return Err(Unsupported);
                }
                row["text"] = json!("");
            }
            self.files_json[&path] = row;
            self.files.push(held);
        }
        self.listings.push(Listing {
            dir: parent,
            entries,
            root: depth == 0,
        });
        Ok(())
    }
    fn read_scripts(&mut self, text: &str) -> Result<()> {
        (self.package_name, self.scripts) = Self::parse_manifest(text)?;
        Ok(())
    }
    pub(super) fn parse_manifest(text: &str) -> Result<(Option<String>, Value)> {
        let package: Value = serde_json::from_str(text).map_err(|_| Unsupported)?;
        if package.is_null() {
            return Err(Unsupported);
        }
        let package_name = package["name"].as_str().map(str::to_owned);
        let mut scripts = serde_json::Map::new();
        let mut add = |key: &str, command: &str| -> Result<()> {
            let mut name = key.bytes();
            if name.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
                && name.all(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(&c)) {
                // The original selected-project reader bounds this projection. Validate before a write.
                if scripts.len() >= 512 || command.len() > 8192 {
                    return Err(Unsupported);
                }
                scripts.insert(key.to_owned(), json!(command));
            }
            Ok(())
        };
        match package.get("scripts") {
            Some(Value::Object(rows)) => {
                for (name, value) in rows {
                    if let Some(command) = value.as_str() { add(name, command)?; }
                }
            }
            Some(Value::Array(rows)) => {
                for (index, value) in rows.iter().enumerate() {
                    if let Some(command) = value.as_str() { add(&index.to_string(), command)?; }
                }
            }
            Some(Value::String(value)) => {
                // Object.entries on a JS string uses individual UTF-16 units.
                for (index, unit) in value.encode_utf16().enumerate() {
                    let ch = char::from_u32(unit.into()).ok_or(Unsupported)?;
                    add(&index.to_string(), ch.encode_utf8(&mut [0; 4]))?;
                }
            }
            _ => (),
        }
        Ok((package_name, Value::Object(scripts)))
    }
    pub(super) fn verify(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        if let Some(snapshot)=&self.review_checkout{return snapshot.verify(roots,deadline);}
        roots.check_project_workspace(&self.workspace)?;
        for dir in &self.listings {
            if names(&dir.dir, dir.root, deadline)? != dir.entries {
                return Err(Stale);
            }
        }
        Ok(())
    }
}

pub(super) fn reviewed_files(raw: &str, src: &SourceCapture) -> Result<Vec<Value>> {
    let draft = json_value(raw)?;
    let empty = Vec::new();
    let files = match draft.get("files") {
        None => &empty,
        Some(v) => v.as_array().ok_or(Unsupported)?,
    };
    if files.len() > 8 {
        return Err(Unsupported);
    }
    let mut paths = BTreeSet::new();
    let mut size = 0;
    for f in files {
        let path = f["path"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
            .ok_or(Unsupported)?;
        if !f.as_object().is_some_and(|o| o.len() == 2)
            || !paths.insert(path)
            || path.split('/').any(|part| {
                matches!(
                    part.to_ascii_lowercase().as_str(),
                    ".muse" | ".codex" | ".config" | "auth.json" | ".mcp.json"
                )
            })
        {
            return Err(Unsupported);
        }
        let stored = &src.files_json[path];
        if stored["binary"] != false || f["hash"] != stored["hash"] {
            return Err(Stale);
        }
        let text = stored["text"].as_str().ok_or(Unsupported)?;
        size += json!({"path":path,"hash":f["hash"],"text":text})
            .to_string()
            .encode_utf16()
            .count();
        if size > 24000 {
            return Err(Unsupported);
        }
    }
    Ok(files.clone())
}
