impl OrdinaryProjectDocuments {
    /// Retain the selected project's folder chain and one independently authorized
    /// HTML file. Callers must also match its bytes to their frozen revision.
    pub fn open_preview_html(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        relative: &str,
        deadline: Instant,
    ) -> Result<(Self, File)> {
        if relative.encode_utf16().count() > 1000 {
            return Err(Unsupported);
        }
        let mut parts = relative.split('/');
        let leaf = parts.next_back().ok_or(Unsupported)?;
        if !ResourceParent::Html.accepts(leaf) {
            return Err(Unsupported);
        }
        let mut owner = Self::hold(profile, project, task, deadline)?;
        for name in parts {
            if owner.ancestry.len() >= 32 || Instant::now() >= deadline {
                return Err(Unsupported);
            }
            let file = open_child(&owner.ancestry.last().ok_or(Stale)?.file, name, true)?;
            owner.ancestry.push(Folder {
                name: name.into(),
                file,
            });
        }
        let held = open_child(&owner.ancestry.last().ok_or(Stale)?.file, leaf, false)?;
        owner.verify_html_file(&held, leaf, deadline)?;
        Ok((owner, held))
    }
}
