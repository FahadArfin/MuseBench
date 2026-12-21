// Side resources are authorized by the format and identity of the open document.
#[derive(Clone, Copy)]
enum ResourceParent {
    Html,
    Markdown,
}
impl ResourceParent {
    fn accepts(self, name: &str) -> bool {
        let extension = name
            .rsplit_once('.')
            .and_then(|(_, ext)| crate::services::document_preview_kind(ext));
        matches!(
            (self, extension),
            (Self::Html, Some(crate::services::DocumentPreviewKind::Html))
                | (
                    Self::Markdown,
                    Some(crate::services::DocumentPreviewKind::Markdown)
                )
        )
    }
    fn allows(self, leaf: &str) -> bool {
        match self {
            Self::Html => crate::services::html_resource_mime(leaf).is_some(),
            Self::Markdown => crate::services::html_resource_mime(leaf).is_some_and(|mime|mime.starts_with("image/")),
        }
    }
}
impl OrdinaryProjectDocuments {
    /// A Windows chooser grants one file. Resolve its containing folder only when
    /// it is independently proven to be in the currently selected saved project.
    pub fn for_chosen_html(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        selected: &File,
        deadline: Instant,
    ) -> Result<Self> {
        Self::hold_resource_folder(
            profile,
            project,
            task,
            selected,
            deadline,
            ResourceParent::Html,
        )
    }
    pub fn for_chosen_markdown(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        selected: &File,
        deadline: Instant,
    ) -> Result<Self> {
        Self::hold_resource_folder(
            profile,
            project,
            task,
            selected,
            deadline,
            ResourceParent::Markdown,
        )
    }
    fn hold_resource_folder(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        selected: &File,
        deadline: Instant,
        kind: ResourceParent,
    ) -> Result<Self> {
        let mut owner = Self::hold(profile, project, task, deadline)?;
        let path = std::path::PathBuf::from(normalized_path(selected, 1)?);
        let root = std::path::PathBuf::from(normalized_path(&owner.ancestry[0].file, 1)?);
        let relative = path.strip_prefix(root).map_err(|_| Unsupported)?;
        let mut pieces = relative.components();
        let name = pieces
            .next_back()
            .and_then(|p| p.as_os_str().to_str())
            .ok_or(Unsupported)?;
        for part in pieces {
            if owner.ancestry.len() >= 32 || Instant::now() >= deadline {
                return Err(Unsupported);
            }
            let name = part.as_os_str().to_str().ok_or(Unsupported)?;
            let held = open_child(&owner.ancestry.last().ok_or(Stale)?.file, name, true)?;
            owner.ancestry.push(Folder {
                name: name.into(),
                file: held,
            });
        }
        owner.verify_resource_file(selected, name, deadline, kind)?;
        Ok(owner)
    }

    pub fn verify_html_file(&self, selected: &File, name: &str, deadline: Instant) -> Result<()> {
        self.verify_resource_file(selected, name, deadline, ResourceParent::Html)
    }
    pub fn verify_markdown_file(
        &self,
        selected: &File,
        name: &str,
        deadline: Instant,
    ) -> Result<()> {
        self.verify_resource_file(selected, name, deadline, ResourceParent::Markdown)
    }
    fn verify_resource_file(
        &self,
        selected: &File,
        name: &str,
        deadline: Instant,
        kind: ResourceParent,
    ) -> Result<()> {
        self.verify(deadline)?;
        if !kind.accepts(name) {
            return Err(Unsupported);
        }
        let parent = &self.ancestry.last().ok_or(Stale)?.file;
        let leaf = open_child(parent, name, false)?;
        if !Fingerprint::read(&leaf)?.same(Fingerprint::read(selected)?, false) {
            return Err(Stale);
        }
        Ok(())
    }

    pub fn html_resource(
        &self,
        selected: &File,
        name: &str,
        relative: &str,
        deadline: Instant,
    ) -> Result<Vec<u8>> {
        self.read_document_resource(selected, name, relative, deadline, ResourceParent::Html)
    }
    pub fn markdown_image(
        &self,
        selected: &File,
        name: &str,
        relative: &str,
        deadline: Instant,
    ) -> Result<Vec<u8>> {
        self.read_document_resource(selected, name, relative, deadline, ResourceParent::Markdown)
    }
    fn read_document_resource(
        &self,
        selected: &File,
        name: &str,
        relative: &str,
        deadline: Instant,
        kind: ResourceParent,
    ) -> Result<Vec<u8>> {
        use std::io::Read;
        self.verify_resource_file(selected, name, deadline, kind)?;
        if relative.encode_utf16().count() > 1000 {
            return Err(Unsupported);
        }
        let mut parts = relative.split('/');
        let leaf = parts.next_back().ok_or(Unsupported)?;
        if !eligible_name(leaf) || !kind.allows(leaf) {
            return Err(Unsupported);
        }
        let mut folders = Vec::new();
        let base = &self.ancestry.last().ok_or(Stale)?.file;
        for part in parts {
            if folders.len() >= 32 || Instant::now() >= deadline {
                return Err(Unsupported);
            }
            folders.push(open_child(folders.last().unwrap_or(base), part, true)?);
        }
        let file = nt_open_shared(
            Some(folders.last().unwrap_or(base)),
            leaf,
            false,
            true,
            Some(1),
        )?;
        let stamp = Fingerprint::read(&file)?;
        check_regular(&file, stamp.id)?;
        if stamp.size > 16 * 1024 * 1024 {
            return Err(Unsupported);
        }
        let mut bytes = Vec::with_capacity(stamp.size as usize);
        (&file)
            .take(stamp.size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Stale)?;
        if bytes.len() as u64 != stamp.size || !stamp.same(Fingerprint::read(&file)?, false) {
            return Err(Stale);
        }
        self.verify_resource_file(selected, name, deadline, kind)?;
        Ok(bytes)
    }
}
