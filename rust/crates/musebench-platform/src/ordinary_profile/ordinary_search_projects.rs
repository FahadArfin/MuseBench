/// Read each chat against its saved, approved project. Visible result folders
/// stay open through SQLite close. Other folders use a small cache while their
/// identities remain bound to this search until the final verification.
struct ProjectReadLeases<'a> {
    roots: &'a OrdinarySourceRoots,
    recent: std::collections::BTreeMap<String, OrdinaryModelWorkspace>,
    visible: std::collections::BTreeMap<String, OrdinaryModelWorkspace>,
    observed: std::collections::BTreeMap<String, (String, Identity)>,
}
impl<'a> ProjectReadLeases<'a> {
    fn new(roots: &'a OrdinarySourceRoots) -> Self {
        Self {
            roots,
            recent: Default::default(),
            visible: Default::default(),
            observed: Default::default(),
        }
    }
    fn observe(&mut self, project: &str, root: &str) -> Result<(), ReadError> {
        if self.visible.contains_key(project) || self.recent.contains_key(project) {
            return Ok(());
        }
        if self.recent.len() == 12 {
            self.roots.revalidate().map_err(|_| ReadError::Stale)?;
            for lease in self.recent.values() {
                OrdinarySourceRoots::revalidate_project_child(lease)
                    .map_err(|_| ReadError::Stale)?;
            }
            self.recent.clear();
        }
        let lease = self
            .roots
            .open_checked_project_child(root)
            .map_err(|_| ReadError::Stale)?;
        let folder = &lease.held.last().ok_or(ReadError::Stale)?.file;
        let identity = file_identity(folder).map_err(|_| ReadError::Stale)?;
        if let Some((original_path, old)) = self.observed.get(project) {
            if old != &identity || original_path != root {
                return Err(ReadError::Stale);
            }
        } else {
            self.observed
                .insert(project.to_owned(), (root.to_owned(), identity));
        }
        self.recent.insert(project.to_owned(), lease);
        Ok(())
    }
    fn keep_visible(&mut self, project: &str) {
        if let Some(lease) = self.recent.remove(project) {
            self.visible.insert(project.to_owned(), lease);
        }
    }
    fn pin_observed(&mut self, project: &str) -> Result<(), ReadError> {
        let path = self
            .observed
            .get(project)
            .ok_or(ReadError::Stale)?
            .0
            .clone();
        self.observe(project, &path)?;
        self.keep_visible(project);
        Ok(())
    }
    fn finish(self, deadline: Instant) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        for (project, (path, identity)) in &self.observed {
            if Instant::now() >= deadline {
                return Err(ProfileError::IdentityChanged);
            }
            if let Some(lease) = self
                .visible
                .get(project)
                .or_else(|| self.recent.get(project))
            {
                OrdinarySourceRoots::revalidate_project_child(lease)?;
            } else {
                let lease = self.roots.open_checked_project_child(path)?;
                let dir = &lease.held.last().ok_or(ProfileError::IdentityChanged)?.file;
                if file_identity(dir)? != *identity {
                    return Err(ProfileError::IdentityChanged);
                }
                OrdinarySourceRoots::revalidate_project_child(&lease)?;
            }
        }
        self.roots.revalidate()
    }
}

impl OrdinarySourceRoots {
    /// Aggregate saved chat metadata under one DB snapshot. Every contributing
    /// project is checked even when its chats do not fit the returned page.
    fn read_chat_inventory_db<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
        visible: impl FnOnce(&T) -> Vec<String>,
    ) -> Result<Option<T>, ProfileError> {
        let mut scopes = ProjectReadLeases::new(self);
        let result=self.with_bootstrap_db(deadline,|db|{
            check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let mut query=db.prepare("WITH app_data AS MATERIALIZED (SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=16777216),
                owners(id) AS MATERIALIZED (SELECT json_extract(t.value,'$.projectId') FROM app_data a,json_each(a.json,'$.tasks') t
                    UNION SELECT json_extract(json,'$.activeProject.id') FROM app_data),
                registered(id,root,copies) AS MATERIALIZED (SELECT json_extract(j.value,'$.id'),json_extract(j.value,'$.root'),count(*)
                    FROM app_data a,json_each(a.json,'$.projects') j GROUP BY json_extract(j.value,'$.id'))
                SELECT o.id,r.root,r.copies,p.json->>'$.id',p.json->>'$.root' FROM owners o LEFT JOIN registered r ON r.id=o.id
                LEFT JOIN projects p ON p.id=o.id WHERE o.id IS NOT NULL LIMIT 25002")?;
            let mut rows=query.query([])?;
            while let Some(row)=rows.next()?{
                let id:String=row.get(0)?;let root:String=row.get(1)?;
                if Instant::now()>=deadline||id.is_empty()||id.len()>800||id.contains('\0')||scopes.observed.len()>=25001
                    ||row.get::<_,Option<i64>>(2)?!=Some(1)||row.get::<_,Option<String>>(3)?.as_deref()!=Some(&id)
                    ||row.get::<_,Option<String>>(4)?.as_deref()!=Some(&root){return Err(ReadError::Stale);}
                scopes.observe(&id,&root)?;
            }
            let value=read(db)?;
            let exact:std::collections::BTreeSet<_>=visible(&value).into_iter().collect();
            if exact.len()>SIDEBAR_PAGE_SIZE{return Err(ReadError::Compatibility);}
            for project in exact{scopes.pin_observed(&project)?;}
            Ok(value)
        })?;
        if result.is_some() {
            scopes.finish(deadline)?;
        }
        Ok(result)
    }
}
