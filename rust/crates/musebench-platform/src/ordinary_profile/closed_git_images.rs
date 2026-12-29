use super::*;
use crate::ordinary_profile::CliEnvironment;
use std::io::Write;

const PINS: [(&str, &str); 6] = [
    (
        "git.exe",
        "fe0e064c8283dc50b1ce11a8b90d2ec1b68b5dc714ff0b8a8534bb9c43d1d02e",
    ),
    (
        "libiconv-2.dll",
        "ff31fa811f9c07cc7fdaa68c9e8bca3a7b4fdf6e0a079a58175ea58ba139c7ae",
    ),
    (
        "libintl-8.dll",
        "a0b53becf2f7a3ebb98390dddad3eb28028725b42577b088cb5dd14fd9fa84c8",
    ),
    (
        "libpcre2-8-0.dll",
        "21d741e2c5089776a535587cd5fcd933b51054e16bf8e50855e74e68b3790228",
    ),
    (
        "libwinpthread-1.dll",
        "ec38f2cade6b19a468d6498d311e988e8feb25fe9a26befd1b01fbcebcbe32e5",
    ),
    (
        "zlib1.dll",
        "cb7ab3788d10940df874acd97b1821bbb5ee4a91f3eec11982bb5bf7a3c96443",
    ),
];
pub(super) struct GitImages {
    parent: File,
    home_name: String,
    home_id: Identity,
    bin_id: Identity,
    index_dir_id: Identity,
    index_dir: Option<File>,
    index_id: std::sync::Mutex<Option<Identity>>,
    home: Option<File>,
    bin: Option<File>,
    files: Vec<(String, Identity, File)>,
    hooks: Option<(Identity, File)>,
    cwd: PathBuf,
    exe: PathBuf,
    guard: PathBuf,
    cli: CliEnvironment,
    uncertain: std::sync::atomic::AtomicBool,
}
fn folder(parent: &File, name: &str) -> Result<File> {
    let f = open_render_directory(parent, name, true)?;
    check_directory(&f)?;
    Ok(f)
}
fn write_new(parent: &File, name: &str, bytes: &[u8]) -> Result<(Identity, File)> {
    let mut file = open_relative(parent, name, true, true)?;
    let id = file_identity(&file).map_err(|_| Unknown)?;
    check_regular(&file, id).map_err(|_| Unknown)?;
    if file.write_all(bytes).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        return Err(if retire_checked(parent, name, true, id) { Stale } else { Unknown });
    }
    drop(file);
    let verified = (|| {
        let held = optional_leaf(parent, name, true)?.ok_or(Stale)?;
        if file_identity(&held)? != id || bounded_bytes(&held, bytes.len())? != bytes {
            return Err(Stale);
        }
        Ok(held)
    })();
    match verified {
        Ok(held) => Ok((id, held)),
        Err(error) => Err(if retire_checked(parent, name, true, id) { error } else { Unknown }),
    }
}
fn retire_checked(parent: &File, name: &str, regular: bool, id: Identity) -> bool {
    if let Ok(file) = open_relative_for_delete(parent, name, regular) {
        if file_identity(&file).ok() == Some(id) {
            if mark_delete_on_close(&file).is_ok() {
                drop(file);
                return matches!(optional_leaf(parent, name, regular), Ok(None));
            }
        }
    }
    false
}
// Drop cannot return an error. Cleanup is best effort and never deletes an
// entry whose identity changed. A failed deletion may leave private staged
// files behind. Write failures use retire_checked and report Unknown when
// cleanup cannot be confirmed; uncertain Git outcomes deliberately retain
// all images for recovery.
fn retire(parent: &File, name: &str, regular: bool, id: Identity) {
    if let Ok(file) = open_relative_for_delete(parent, name, regular) {
        if file_identity(&file).ok() == Some(id) {
            let _ = mark_delete_on_close(&file);
        }
    }
}

#[cfg(test)]
mod staged_cleanup_tests {
    use super::*;
    #[test]
    fn staged_cleanup_rejects_other_identity_and_removes_owned_files() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("muse-git-image-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&dir).unwrap();
        let pins = pin_existing(&dir).unwrap();
        let parent = &pins.last().file;
        let (old_id, old) = write_new(parent, "old", b"old").unwrap();
        let (new_id, new) = write_new(parent, "new", b"new").unwrap();
        drop(old);
        drop(new);
        assert!(!retire_checked(parent, "new", true, old_id));
        assert_eq!(std::fs::read(dir.join("new")).unwrap(), b"new");
        assert!(retire_checked(parent, "new", true, new_id));
        assert!(retire_checked(parent, "old", true, old_id));
        drop(pins);
        std::fs::remove_dir(dir).unwrap();
    }
}
// Runs on the releasing thread. Filesystem open/disposition calls are
// synchronous and have no hard OS deadline. The index mutex only protects
// an identity assignment and is never held across filesystem operations.
impl Drop for GitImages {
    fn drop(&mut self) {
        if self.uncertain.load(Ordering::Acquire) {
            return;
        }
        if let (Some(home), Some(bin)) = (self.home.take(), self.bin.take()) {
            for (name, id, file) in self.files.drain(..) {
                drop(file);
                retire(&bin, &name, true, id);
            }
            if let Some((id, file)) = self.hooks.take() {
                drop(file);
                retire(&home, "no-hooks", true, id);
            }
            drop(bin);
            retire(&home, "bin", false, self.bin_id);
            if let Some(index) = self.index_dir.take() {
                if let Some(id) = self.index_id.lock().ok().and_then(|v| *v) {
                    retire(&index, "new.index", true, id);
                }
                drop(index);
                retire(&home, "index", false, self.index_dir_id);
            }
            drop(home);
            retire(&self.parent, &self.home_name, false, self.home_id);
        }
    }
}
impl GitImages {
    pub(super) fn acquire(roots: &OrdinarySourceRoots, deadline: Instant) -> Result<Self> {
        let bin = Path::new(r"C:\Program Files\Git\mingw64\bin");
        #[cfg(test)]
        let fixture = std::env::var_os("MUSEBENCH_TEST_GIT_BIN").map(std::path::PathBuf::from);
        #[cfg(test)]
        let bin = fixture.as_deref().unwrap_or(bin);
        let install = pin_existing(bin)?;
        let mut images = Vec::new();
        for (name, pin) in PINS {
            if Instant::now() >= deadline {
                return Err(Unsupported);
            }
            // Git for Windows installs its dispatcher with hardlinked builtin names.
            // Only bytes from this fixed path are read. The private staged image is
            // independently hash-checked, single-linked and held during launch.
            let file = nt_open_shared(Some(&install.last().file), name, false, true, Some(1))?;
            let meta = file.metadata().map_err(|_| Stale)?;
            if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
                return Err(Unsupported);
            }
            let b = bounded_bytes(&file, 8 * 1024 * 1024)?;
            if format!("{:x}", Sha256::digest(&b)) != pin {
                return Err(Unsupported);
            }
            images.push((name, b));
        }
        install.revalidate()?;
        let cli = roots.cli_environment()?;
        let parent = roots.handles.directories[0]
            .file
            .try_clone()
            .map_err(|_| Stale)?;
        let mut entropy = [0; 16];
        getrandom::fill(&mut entropy).map_err(|_| Unsupported)?;
        let name = format!("managed-git-{:032x}", u128::from_be_bytes(entropy));
        let home = folder(&parent, &name)?;
        let bin = folder(&home, "bin")?;
        let index_dir = folder(&home, "index")?;
        let cwd = PathBuf::from(
            normalized_path(&home, 0)?
                .strip_prefix(r"\\?\")
                .ok_or(Unsupported)?,
        );
        let mut tool = Self {
            parent,
            home_name: name,
            home_id: file_identity(&home)?,
            bin_id: file_identity(&bin)?,
            index_dir_id: file_identity(&index_dir)?,
            index_dir: Some(index_dir),
            index_id: None.into(),
            home: Some(home),
            bin: Some(bin),
            files: Vec::new(),
            hooks: None,
            exe: cwd.join("bin/git.exe"),
            guard: cwd.join("no-hooks"),
            cwd,
            cli,
            uncertain: false.into(),
        };
        tool.hooks = Some(write_new(
            tool.home.as_ref().ok_or(Stale)?,
            "no-hooks",
            b"",
        )?);
        for (name, b) in images {
            let (id, f) = write_new(tool.bin.as_ref().ok_or(Stale)?, name, &b)?;
            tool.files.push((name.into(), id, f));
        }
        tool.verify()?;
        Ok(tool)
    }
    fn verify(&self) -> Result<()> {
        let checked = |dir: &File, names: &[&str]| -> Result<()> {
            let mut expected: BTreeSet<_> = names.iter().map(|n| n.to_string()).collect();
            for e in std::fs::read_dir(normalized_path(dir, 1)?).map_err(|_| Stale)? {
                let n = e
                    .map_err(|_| Stale)?
                    .file_name()
                    .into_string()
                    .map_err(|_| Stale)?;
                if !expected.remove(&n) {
                    return Err(Stale);
                }
            }
            if !expected.is_empty() {
                return Err(Stale);
            }
            Ok(())
        };
        checked(
            self.bin.as_ref().ok_or(Stale)?,
            &PINS.iter().map(|p| p.0).collect::<Vec<_>>(),
        )?;
        checked(
            self.home.as_ref().ok_or(Stale)?,
            &["bin", "no-hooks", "index"],
        )?;
        Ok(())
    }
    pub(super) fn read_index(&self) -> Result<Vec<u8>> {
        let parent = self.index_dir.as_ref().ok_or(Stale)?;
        if optional_leaf(parent, "new.index.lock", true)?.is_some() {
            return Err(Stale);
        }
        let f = optional_leaf(parent, "new.index", true)?.ok_or(Stale)?;
        *self.index_id.lock().map_err(|_| Stale)? = Some(file_identity(&f)?);
        bounded_bytes(&f, 2 * 1024 * 1024)
    }
    pub(super) fn run(
        &self,
        root: &Path,
        git: &Path,
        common: &Path,
        cmd: crate::process::LocalGitStep<'_>,
        deadline: Instant,
        check: impl Fn() -> bool,
    ) -> Result<(u32, Vec<u8>)> {
        if self.uncertain.load(Ordering::Acquire) {
            return Err(Unknown);
        }
        self.verify()?;
        // Ref/object directories can be added after a review by another local Git
        // operation. Inspect and hold the current metadata through this command.
        let common_chain = pin_existing(common)?;
        let mut metadata = Vec::new();
        tree::hold_metadata(
            common_chain.last().file.try_clone().map_err(|_| Stale)?,
            &mut metadata,
            0,
            deadline,
        )?;
        if let crate::process::LocalGitStep::PublishReviewed {branch, ..} = &cmd {
            let reference = Path::new("refs").join("heads").join(*branch);
            let tip = common.join(&reference);
            let writable = [tip.clone(), common.join("logs").join(reference), git.join("logs/HEAD")];
            let mut pinned = Vec::with_capacity(metadata.len());
            let mut found = false;
            for file in metadata {
                let path = normalized_path(&file, 0)?;
                let path = Path::new(path.strip_prefix(r"\\?\").ok_or(Unsupported)?);
                if writable.iter().any(|candidate| candidate == path) {
                    check_regular(&file, file_identity(&file)?)?;
                    found |= path == tip;
                } else {
                    pinned.push(file);
                }
            }
            if !found { return Err(Stale); }
            metadata = pinned;
        }
        let _leases = metadata;
        let location = crate::process::LocalGitLocation {
            image: &self.files.first().ok_or(Stale)?.2,
            executable: &self.exe,
            home: &self.cwd,
            hooks: &self.guard,
            root,
            git,
            common,
            cli: &self.cli,
        };
        crate::process::run_local_git(
            location,
            cmd,
            deadline.min(Instant::now() + std::time::Duration::from_secs(15)),
            || check() && self.verify().is_ok(),
        )
        .map_err(|e| {
            if e == crate::process::ProcessError::CleanupUnknown {
                self.uncertain.store(true, Ordering::Release);
                Unknown
            } else {
                Unsupported
            }
        })
    }
}
