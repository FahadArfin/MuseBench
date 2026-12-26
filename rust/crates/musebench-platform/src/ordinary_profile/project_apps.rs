//! Open a reviewed project in an installed app. Neither the executable
//! nor a command line can be supplied by a chat, project, or model.
#[path="project_app_registry.rs"]
mod registry;
use super::{
    Identity, MEMBERS_LIMIT, OrdinaryModelWorkspace, OrdinaryProfile, OrdinarySourceRoots, Result,
    Stale, Unsupported, check_regular, current_schema, database_file, file_identity, navigation,
    normalized_path, valid_id,
};
use crate::ordinary_profile::native::known_folder;
use rusqlite::{OptionalExtension, params};
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::Instant,
};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_Windows};

/// Keep the saved project and its retained directory alive while the user
/// reviews the application. A chat or named action is never part of this grant.
pub struct SavedProjectLauncher {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    db: Identity,
    project: String,
    root: String,
    review: Arc<()>,
}

fn active_location(
    roots: &OrdinarySourceRoots,
    project: &str,
    deadline: Instant,
) -> Result<(Identity, String)> {
    if Instant::now() >= deadline { return Err(Stale); }
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Unsupported)?;
    let held = database_file(roots, 3)?;
    let id = file_identity(&held)?;
    // The projected reader also checks unique membership and the root in
    // app.projects, with the same live WAL and directory leases as the sidebar.
    let root = roots.read_existing_project_snapshot(project, deadline, |db| -> Result<String> {
        current_schema(db)?;
        db.query_row(
            "SELECT json_extract(p.json,'$.root') FROM app a JOIN projects p ON p.id=?1
             WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=?2 AND length(CAST(p.json AS BLOB))<=?2
               AND json_type(a.json,'$.activeProject.id')='text'
               AND json_extract(a.json,'$.activeProject.id')=p.id
               AND json_extract(p.json,'$.id')=p.id
               AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')",
            params![project, MEMBERS_LIMIT],
            |row| row.get(0),
        ).optional()?.ok_or(Stale)
    })?.ok_or(Stale)??;
    check_regular(&database_file(roots, 3)?, id)?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Unsupported)?;
    Ok((id, root))
}

impl SavedProjectLauncher {
    pub fn inspect(profile: Arc<OrdinaryProfile>, project: &str, deadline: Instant) -> Result<Self> {
        if !valid_id(project) || Instant::now() >= deadline { return Err(Unsupported); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (db, root) = active_location(&roots, project, deadline)?;
        if root.len() > 1024 || root.chars().any(|c| {
            c.is_control() || matches!(c, '"' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }) {
            return Err(Unsupported);
        }
        let workspace = roots.hold_project_workspace(&root)?;
        let source = Self { roots, workspace, db, project: project.into(), root, review: Arc::new(()) };
        source.check_folder(deadline)?;
        Ok(source)
    }

    pub fn project(&self) -> &str { &self.project }
    pub fn folder(&self) -> &str { &self.root }

    fn check_folder(&self, deadline: Instant) -> Result<()> {
        self.roots.check_project_workspace(&self.workspace)?;
        let dir = navigation::project_document_root(&self.roots, &self.workspace)?;
        if normalized_path(&dir, 0)?.strip_prefix(r"\\?\") != Some(self.root.as_str())
            || Instant::now() >= deadline
        {
            return Err(Stale);
        }
        Ok(())
    }

    fn verify(&self, deadline: Instant) -> Result<()> {
        let (db, root) = active_location(&self.roots, &self.project, deadline)?;
        if self.db != db || self.root != root { return Err(Stale); }
        self.check_folder(deadline)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum App {
    Explorer,
    Code,
    Studio,
    Terminal,
    Bash,
    Wsl,
}
pub struct ProjectApp {
    app: App,
    program: PathBuf,
    folder: String,
    review: Arc<()>,
    distro: Option<(String,String)>,
    _held: Vec<File>,
}
fn checked(path: &Path) -> Option<Vec<File>> {
    if !path.is_absolute() || !path.to_str()?.as_bytes().get(1).is_some_and(|b| *b == b':') {
        return None;
    }
    let mut held = vec![];
    for p in path.ancestors().skip(1).filter(|p| p.parent().is_some()) {
        let dir = OpenOptions::new()
            .access_mode(0x80)
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(p)
            .ok()?;
        let meta = dir.metadata().ok()?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return None;
        }
        held.push(dir);
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
        return None;
    }
    held.push(file);
    Some(held)
}
#[path="project_review_editor.rs"]
mod review_editor;
pub use review_editor::PreparedCodeFile;

fn code_programs() -> impl Iterator<Item=PathBuf> {
    [
        known_folder(&FOLDERID_ProgramFiles).ok().map(|base| base.join(r"Microsoft VS Code\Code.exe")),
        known_folder(&FOLDERID_LocalAppData).ok().map(|base| base.join(r"Programs\Microsoft VS Code\Code.exe")),
    ].into_iter().flatten()
}

fn app_command(program: &Path) -> Option<Command> {
    let mut command = Command::new(program);
    let base = program.parent()?;
    command
        .current_dir(base)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.env_clear();
    for key in [
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "PATH",
        "PATHEXT",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "USERNAME",
        "USERDOMAIN",
        "COMPUTERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "PUBLIC",
        "OS",
        "PROCESSOR_ARCHITECTURE",
    ] {
        if let Some(v) = std::env::var_os(key) {
            command.env(key, v);
        }
    }
    Some(command)
}

impl SavedProjectLauncher {
    pub fn installed_project_apps(&self, deadline: Instant) -> Vec<ProjectApp> {
        let mut apps = Vec::<ProjectApp>::new();
        if self.verify(deadline).is_err() {
            return apps;
        }
        let mut add = |app, program: PathBuf| {
            if Instant::now() >= deadline || apps.iter().any(|a| a.app == app) || !program.is_file()
            {
                return;
            }
            let distro=if app==App::Wsl{
                let Some(default)=registry::distro() else {return};
                Some(default)
            }else{None};
            if let Some(held) = checked(&program) {
                apps.push(ProjectApp {
                    app,
                    program,
                    folder: self.root.clone(),
                    review: self.review.clone(),
                    distro,
                    _held: held,
                });
            }
        };
        if let Ok(win) = known_folder(&FOLDERID_Windows) {
            add(App::Explorer, win.join("explorer.exe"));
            add(App::Terminal, win.join(r"System32\cmd.exe"));
            add(App::Wsl, win.join(r"System32\wsl.exe"));
        }
        if let Some(studio)=registry::studio(){add(App::Studio,studio);}
        for program in code_programs() { add(App::Code, program); }
        if let Ok(base) = known_folder(&FOLDERID_ProgramFiles) {
            add(App::Bash, base.join(r"Git\git-bash.exe"));
            for year in ["18", "2022"] {
                for edition in ["Enterprise", "Professional", "Community", "Preview"] {
                    add(
                        App::Studio,
                        base.join("Microsoft Visual Studio")
                            .join(year)
                            .join(edition)
                            .join(r"Common7\IDE\devenv.exe"),
                    );
                }
            }
        }
        if let Ok(base) = known_folder(&FOLDERID_LocalAppData) {
            add(App::Bash, base.join(r"Programs\Git\git-bash.exe"));
        }
        apps
    }
    pub fn launch_project_app(
        &self,
        app: &ProjectApp,
        deadline: Instant,
        foreground: impl Fn() -> bool,
    ) -> bool {
        if !Arc::ptr_eq(&self.review, &app.review) || self.root != app.folder
            || self.verify(deadline).is_err()
        {
            return false;
        }
        let Some(mut command) = app_command(&app.program) else { return false };
        match app.app {
            App::Explorer | App::Code => {
                command.arg(&self.root);
            }
            App::Studio => {
                command
                    .arg("/Command")
                    .arg(format!("File.OpenFolder \"{}\"", self.root));
            }
            App::Terminal => {
                use std::os::windows::process::CommandExt;
                command
                    .current_dir(&self.root)
                    .arg("/d")
                    .creation_flags(0x10);
                command
                    .stdin(Stdio::inherit())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit());
            }
            App::Bash => {
                command.arg(format!("--cd={}", self.root));
            }
            App::Wsl => {
                use std::os::windows::process::CommandExt;
                let Some(expected)=app.distro.as_ref() else{return false};
                if registry::distro().as_ref()!=Some(expected){return false}
                command.arg("--distribution").arg(&expected.1).arg("--cd").arg(&self.root).creation_flags(0x10);
                command
                    .stdin(Stdio::inherit())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit());
            }
        }
        Instant::now() < deadline && foreground() && command.spawn().is_ok()
    }
}
impl ProjectApp {
    pub fn distribution(&self)->Option<&str>{self.distro.as_ref().map(|(_,name)|name.as_str())}
    pub fn label(&self) -> &'static str {
        match self.app {
            App::Explorer => "File Explorer",
            App::Code => "VS Code",
            App::Studio => "Visual Studio",
            App::Terminal => "Command Prompt",
            App::Bash => "Git Bash",
            App::Wsl => "WSL",
        }
    }
    pub fn executable(&self) -> &Path {
        &self.program
    }
    pub fn folder(&self) -> &str {
        &self.folder
    }
}
