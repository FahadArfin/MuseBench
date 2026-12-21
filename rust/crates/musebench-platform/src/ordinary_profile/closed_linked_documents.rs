pub(super) struct BoundMessage {
    message: String,
    revision: String,
    index: usize,
    path: String,
    leaf: File,
    stamp: Fingerprint,
}
impl BoundMessage {
    pub(super) fn owns_name(&self, name: &str) -> bool {
        self.path.rsplit('/').next() == Some(name)
    }
    pub(super) fn verify(&self, owner: &OrdinaryProjectDocuments, deadline: Instant) -> Result<()> {
        let current = owner.roots.reviewed_message_link(
            &owner.project,
            &owner.task,
            &owner.location,
            &self.message,
            &self.revision,
            self.index,
            deadline,
        )?;
        if current.as_deref() != Some(&self.path)
            || !self.stamp.same(Fingerprint::read(&self.leaf)?, false)
        {
            return Err(Stale);
        }
        Ok(())
    }
}
impl OrdinaryProjectDocuments {
    pub(crate) fn supports_link(path: &str) -> bool {
        let mut components = path.split('/');
        let Some(name) = components.next_back() else {
            return false;
        };
        eligible_name(name)
            && file_kind(name)
            && components.clone().take(33).count() <= 32
            && components.all(eligible_name)
    }
    /// Open the selected saved message's row through retained relative filesystem handles.
    pub fn open_message_link(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        message: &str,
        revision: &str,
        index: usize,
        deadline: Instant,
    ) -> Result<(Self, File)> {
        let mut owner = Self::hold(profile, project, task, deadline)?;
        let path = owner
            .roots
            .reviewed_message_link(
                project,
                task,
                &owner.location,
                message,
                revision,
                index,
                deadline,
            )?
            .ok_or(Stale)?;
        if !Self::supports_link(&path) {
            return Err(Unsupported);
        }
        let mut components = path.split('/');
        let leaf_name = components.next_back().ok_or(Unsupported)?;
        for name in components {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let file = open_child(&owner.ancestry.last().ok_or(Stale)?.file, name, true)?;
            owner.ancestry.push(Folder {
                name: name.to_owned(),
                file,
            });
        }
        let leaf = open_child(&owner.ancestry.last().ok_or(Stale)?.file, leaf_name, false)?;
        let stamp = Fingerprint::read(&leaf)?;
        if !allowed_file_size(leaf_name, stamp.size) {
            return Err(Unsupported);
        }
        let file = leaf.try_clone().map_err(|_| Stale)?;
        owner.linked = Some(BoundMessage {
            message: message.to_owned(),
            revision: revision.to_owned(),
            index,
            path,
            leaf,
            stamp,
        });
        owner.verify(deadline)?;
        Ok((owner, file))
    }
}
