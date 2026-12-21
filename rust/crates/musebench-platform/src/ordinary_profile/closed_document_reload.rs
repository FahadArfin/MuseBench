impl OrdinaryProjectDocuments {
    /// A refresh is a new review of the same named project file. A listing click
    /// still requires its original fingerprint, including the last-write time.
    pub fn reload_preview(
        &self,
        source: &DocumentCommentSource,
        deadline: Instant,
    ) -> Result<File> {
        self.verify(deadline)?;
        let parent = &self.ancestry.last().ok_or(Stale)?.file;
        let reviewed = match &self.linked {
            Some(link) => link.owns_name(&source.name),
            None => self
                .entries
                .iter()
                .any(|e| !e.row.directory && e.row.name == source.name),
        };
        if !reviewed || !same_path(&normalized_path(parent, 1)?, &source.parent) {
            return Err(Stale);
        }
        let file = open_child(parent, &source.name, false)?;
        if !allowed_file_size(&source.name, Fingerprint::read(&file)?.size) {
            return Err(Unsupported);
        }
        self.verify(deadline)?;
        Ok(file)
    }
}
