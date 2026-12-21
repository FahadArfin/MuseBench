//! A named command is data until a separate runner obtains the user's approval.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;

const MAX_BYTES: usize = 65_536;
const FILENAME: &str = "actions.json";

fn cleanup_unidentified_stage<T, E>(identity: std::result::Result<T, E>, cleanup: impl FnOnce() -> bool, cleanup_error: E) -> std::result::Result<T, E> {
    match identity {
        Ok(id) => Ok(id),
        Err(error) => if cleanup() { Err(error) } else { Err(cleanup_error) },
    }
}


#[path = "project_action_definition.rs"]
mod definition;
pub use definition::{ProjectActionCommands, ProjectActionInput};

#[derive(Clone)]
pub struct SavedActionDefinition {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub folder: String,
    pub command: Option<String>,
    pub shell: String,
    pub timeout_seconds: u32,
    pub definition: ProjectActionInput,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    actions: Vec<ProjectActionInput>,
}
#[derive(PartialEq)]
struct ManifestStamp {
    directory: Option<Identity>,
    file: Option<Identity>,
    folders: Vec<Identity>,
    revision: String,
}
pub struct SavedProjectActions {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    db: Identity,
    project: String,
    task: String,
    root: String,
    stamp: ManifestStamp,
    actions: Vec<SavedActionDefinition>,
}

fn folder(root: &File, cwd: &str, deadline: Instant) -> Result<File> {
    let mut dir = root.try_clone().map_err(|_| Stale)?;
    if cwd != "." {
        for name in cwd.split('/') {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            dir = optional_leaf(&dir, name, false)?.ok_or(Unsupported)?;
        }
    }
    Ok(dir)
}
fn win_path(file: &File) -> Result<String> {
    normalized_path(file, 0)?
        .strip_prefix(r"\\?\")
        .map(str::to_owned)
        .ok_or(Unsupported)
}
fn read(
    root: &File,
    location: &str,
    deadline: Instant,
) -> Result<(ManifestStamp, Vec<SavedActionDefinition>)> {
    if Instant::now() >= deadline || win_path(root)? != location {
        return Err(Stale);
    }
    let dir = optional_leaf(root, ".musebench", false)?;
    let file = match dir.as_ref() {
        Some(d) => optional_leaf(d, FILENAME, true)?,
        None => None,
    };
    let raw = file
        .as_ref()
        .map(|f| bounded_bytes(f, MAX_BYTES))
        .transpose()?;
    // Node's Buffer.toString('utf8') replaces malformed sequences before parsing.
    let text = raw.as_ref().map(|bytes| String::from_utf8_lossy(bytes));
    let obj = match text.as_deref() {
        Some(s) => serde_json::from_str::<Manifest>(s).map_err(|_| Unsupported)?,
        None => Manifest {
            version: 1,
            actions: Vec::new(),
        },
    };
    if obj.version != 1 || obj.actions.len() > 50 {
        return Err(Unsupported);
    }
    let mut ids = HashSet::new();
    let mut folders = Vec::new();
    let mut actions = Vec::new();
    for mut definition in obj.actions {
        definition.normalize()?;
        if !ids.insert(definition.id.clone()) {
            return Err(Unsupported);
        }
        let dir = folder(root, &definition.cwd, deadline)?;
        let resolved = win_path(&dir)?;
        let expected = if definition.cwd == "." {
            location.to_string()
        } else {
            format!(
                r"{}\{}",
                location.trim_end_matches('\\'),
                definition.cwd.replace('/', "\\")
            )
        };
        if resolved != expected {
            return Err(Stale);
        }
        folders.push(file_identity(&dir)?);
        actions.push(SavedActionDefinition {
            id: definition.id.clone(),
            name: definition.name.clone(),
            cwd: definition.cwd.clone(),
            command: definition.commands.get("win32").map(str::to_owned),
            folder: resolved,
            shell: "Windows PowerShell".into(),
            timeout_seconds: definition.timeout_seconds,
            definition,
        });
    }
    let paths = actions.iter().map(|a| &a.folder).collect::<Vec<_>>();
    let revision = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(location, "win32", text.as_deref(), paths))
                .map_err(|_| Unsupported)?
        )
    );
    Ok((
        ManifestStamp {
            directory: dir.as_ref().map(file_identity).transpose()?,
            file: file.as_ref().map(file_identity).transpose()?,
            folders,
            revision,
        },
        actions,
    ))
}

impl SavedProjectActions {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        let task = task.ok_or(Unsupported)?;
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (db, location) = project_documents::selected_location(&roots, project, task, deadline)?;
        let workspace = roots.hold_project_workspace(&location)?;
        let root = navigation::project_document_root(&roots, &workspace)?;
        let (stamp, actions) = read(&root, &location, deadline)?;
        let result = Self {
            roots,
            workspace,
            db,
            project: project.into(),
            task: task.into(),
            root: location,
            stamp,
            actions,
        };
        result.owner(deadline)?;
        Ok(result)
    }
    pub(crate) fn belongs_to(&self, profile: &Arc<OrdinaryProfile>) -> bool {
        Arc::ptr_eq(&self.roots.profile, profile)
    }
    pub fn actions(&self) -> &[SavedActionDefinition] {
        &self.actions
    }
    pub fn revision(&self) -> &str {
        &self.stamp.revision
    }
    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn task(&self) -> &str {
        &self.task
    }
    fn owner(&self, deadline: Instant) -> Result<File> {
        self.roots.check_project_workspace(&self.workspace)?;
        let (db, location) =
            project_documents::selected_location(&self.roots, &self.project, &self.task, deadline)?;
        if db != self.db || location != self.root {
            return Err(Stale);
        }
        navigation::project_document_root(&self.roots, &self.workspace)
    }
    pub fn verify(&self, deadline: Instant) -> Result<()> {
        let root = self.owner(deadline)?;
        if read(&root, &self.root, deadline)?.0 != self.stamp {
            return Err(Stale);
        }
        Ok(())
    }
    /// Keep each ancestor of the reviewed working directory immovable through dispatch.
    pub fn hold_action_folder(&self, id: &str, deadline: Instant) -> Result<Vec<File>> {
        let row = self
            .actions
            .iter()
            .position(|a| a.id == id)
            .ok_or(Unsupported)?;
        let mut held = vec![self.owner(deadline)?];
        if self.actions[row].cwd != "." {
            for component in self.actions[row].cwd.split('/') {
                held.push(
                    optional_leaf(held.last().ok_or(Stale)?, component, false)?.ok_or(Stale)?,
                );
            }
        }
        if file_identity(held.last().ok_or(Stale)?)? != self.stamp.folders[row] {
            return Err(Stale);
        }
        self.verify(deadline)?;
        Ok(held)
    }
    pub fn save(&self, mut new: ProjectActionInput, deadline: Instant) -> Result<Self> {
        new.normalize()?;
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        self.verify(deadline)?;
        let root = self.owner(deadline)?;
        let _new_dir = folder(&root, &new.cwd, deadline)?;
        let requested = if new.cwd == "." {
            self.root.clone()
        } else {
            format!(
                r"{}\{}",
                self.root.trim_end_matches('\\'),
                new.cwd.replace('/', "\\")
            )
        };
        if win_path(&_new_dir)? != requested {
            return Err(Unsupported);
        }
        let mut actions: Vec<_> = self.actions.iter().map(|r| r.definition.clone()).collect();
        if let Some(existing) = actions.iter_mut().find(|r| r.id == new.id) {
            *existing = new;
        } else {
            actions.push(new);
        }
        if actions.len() > 50 {
            return Err(Unsupported);
        }
        let mut bytes = serde_json::to_vec_pretty(&Manifest {
            version: 1,
            actions,
        })
        .map_err(|_| Unsupported)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_BYTES {
            return Err(Unsupported);
        }
        let directory = match optional_leaf(&root, ".musebench", false)? {
            Some(file) => file,
            None => nt_open_shared(Some(&root), ".musebench", true, false, Some(1))?,
        };
        check_directory(&directory)?;
        let current_dir = file_identity(&directory)?;
        if self.stamp.directory.is_some_and(|old| old != current_dir) {
            return Err(Stale);
        }
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
        let temp_name = format!(".actions-{:032x}.tmp", u128::from_be_bytes(nonce));
        let mut temp =
            nt_open_shared_inner(Some(&directory), &temp_name, true, true, Some(1), true)?;
        let id = cleanup_unidentified_stage(file_identity(&temp).map_err(ColdComposerError::from),
            || mark_delete_on_close(&temp).is_ok(), Unknown)?;
        let mut publication_attempted = false;
        let result = (|| {
            check_regular(&temp, id)?;
            temp.write_all(&bytes)
                .and_then(|_| temp.sync_all())
                .map_err(|_| Stale)?;
            if bounded_bytes(&temp, MAX_BYTES)? != bytes {
                return Err(Stale);
            }
            // Keep the database stable from the last selection check through publication.
            let db = database_file(&self.roots, 1)?;
            check_regular(&db, self.db)?;
            self.owner(deadline)?;
            let (_, _, _, eligible) = read_closed_db(&self.roots, deadline, |db| {
                let eligible:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1
                    AND json_extract(json,'$.reviewContract') IS NULL AND coalesce(json_extract(json,'$.archived'),0)=0
                    AND coalesce(json_extract(json,'$.check.status'),'')<>'running'
                    AND coalesce(json_extract(json,'$.validationRun.status'),'')<>'running')",[&self.task],|r|r.get(0))?;
                Ok(eligible)
            })?;
            if !eligible {
                return Err(Unsupported);
            }
            let (mut check, _) = read(&root, &self.root, deadline)?;
            if check.directory != Some(current_dir) {
                return Err(Stale);
            }
            // Creating an empty configuration directory is the only permitted preimage change.
            check.directory = self.stamp.directory;
            if check != self.stamp {
                return Err(Stale);
            }
            publication_attempted = true;
            if self.stamp.file.is_some() {
                ordinary_appearance_store::replace_project_actions(&temp).map_err(|_| Unknown)?;
            } else {
                fresh_controller::rename_new(&temp, FILENAME).map_err(|_| Unknown)?;
            }
            Ok(())
        })();
        if let Err(err) = result {
            // Once a rename was attempted, the retained handle may name the
            // published file. Do not delete it if the outcome is uncertain.
            if !publication_attempted && mark_delete_on_close(&temp).is_err() {
                return Err(Unknown);
            }
            return Err(err);
        }
        drop(temp);
        let file = optional_leaf(&directory, FILENAME, true)
            .map_err(|_| Unknown)?
            .ok_or(Unknown)?;
        if file_identity(&file).map_err(|_| Unknown)? != id
            || bounded_bytes(&file, MAX_BYTES).map_err(|_| Unknown)? != bytes
        {
            return Err(Unknown);
        }
        Self::inspect(
            self.roots.profile.clone(),
            &self.project,
            Some(&self.task),
            deadline,
        )
        .map_err(|_| Unknown)
    }
}

#[cfg(test)]
mod unidentified_stage_tests {
    use super::cleanup_unidentified_stage;
    use std::cell::Cell;

    #[test]
    fn unidentified_stage_cleanup_preserves_failure_and_reports_cleanup_uncertainty() {
        let called = Cell::new(0);
        let cleanup = || { called.set(called.get() + 1); true };
        assert_eq!(cleanup_unidentified_stage(Ok::<_, u8>(7), cleanup, 9), Ok(7));
        assert_eq!(called.get(), 0);
        assert_eq!(cleanup_unidentified_stage(Err::<u8, _>(3), cleanup, 9), Err(3));
        assert_eq!(called.get(), 1);
        assert_eq!(cleanup_unidentified_stage(Err::<u8, _>(3), || false, 9), Err(9));
    }
}
