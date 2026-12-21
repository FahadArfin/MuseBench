use super::*;

pub(crate) enum LocalGitStep<'a> {
    Config,
    Resolve(&'a str),
    BranchExists(&'a str),
    Tree(&'a str),
    Blob(&'a str),
    CommitBytes(&'a str),
    Add {
        branch: &'a str,
        destination: &'a Path,
        oid: &'a str,
    },
    ReadTree(&'a str),
    Inventory,
    Staged,
    HashFile(&'a Path),
    EmptyIndex,
    AddBlob {
        mode: &'a str,
        blob: &'a str,
        name: &'a str,
    },
    WriteTree,
    CommitTree {
        tree: &'a str,
        parent: &'a str,
    },
    CommitArchive {
        tree: &'a str,
        parent: &'a str,
        index: &'a str,
    },
    ArchivePresent {
        worktree: &'a str,
        archive: &'a str,
    },
    PublishReviewed {
        branch: &'a str,
        parent: &'a str,
        commit: &'a str,
        name: &'a str,
        email: &'a str,
    },
    PublishArchive {
        worktree: &'a str,
        archive: &'a str,
        commit: &'a str,
    },
}
pub(crate) struct LocalGitLocation<'a> {
    pub image: &'a File,
    pub executable: &'a Path,
    pub home: &'a Path,
    pub hooks: &'a Path,
    pub root: &'a Path,
    pub git: &'a Path,
    pub common: &'a Path,
    pub cli: &'a CliEnvironment,
}
#[derive(PartialEq)]
pub(super) struct GitProbe {
    pub(super) args: String,
    home: String,
    common: String,
    private_index: Option<String>,
    identity: Option<(String, String)>,
    pub(super) exit: std::cell::Cell<Option<u32>>,
}
impl GitProbe {
    pub(super) fn environment(&self) -> Result<Vec<u16>, ProcessError> {
        let mut root = vec![0u16; 32768];
        let n = unsafe { GetWindowsDirectoryW(root.as_mut_ptr(), root.len() as u32) } as usize;
        if n == 0 || n >= root.len() {
            return Err(ProcessError::Rejected);
        }
        let windows = String::from_utf16(&root[..n]).map_err(|_| ProcessError::Rejected)?;
        let system = format!("{windows}\\System32");
        let mut block = Vec::new();
        let (name, email) = self.identity.as_ref().map(|(n,e)| (n.as_str(), e.as_str()))
            .unwrap_or(("MuseBench archive", "archive@musebench.local"));
        for (k, v) in [
            ("GIT_ATTR_NOSYSTEM", "1"),
            ("GIT_AUTHOR_EMAIL", email),
            ("GIT_AUTHOR_NAME", name),
            ("GIT_COMMITTER_EMAIL", email),
            ("GIT_COMMITTER_NAME", name),
            ("GIT_COMMON_DIR", self.common.as_str()),
            ("GIT_CONFIG_GLOBAL", "NUL"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("HOME", self.home.as_str()),
            ("PATH", &system),
            ("SystemRoot", &windows),
            ("TEMP", self.home.as_str()),
            ("TMP", self.home.as_str()),
            ("USERPROFILE", self.home.as_str()),
            ("WINDIR", &windows),
        ] {
            block.extend(k.encode_utf16());
            block.push('=' as u16);
            block.extend(v.encode_utf16());
            block.push(0);
            if k == "GIT_CONFIG_NOSYSTEM" {
                if let Some(index) = &self.private_index {
                    block.extend("GIT_INDEX_FILE=".encode_utf16());
                    block.extend(index.encode_utf16());
                    block.push(0);
                }
            }
        }
        block.push(0);
        if block.len() > 32767 {
            return Err(ProcessError::Rejected);
        }
        Ok(block)
    }
}
fn path(p: &Path) -> Result<&str, ProcessError> {
    p.to_str()
        .filter(|v| {
            p.is_absolute() && !v.contains(['"', '\0', '\r', '\n']) && !v.ends_with(['\\', '/'])
        })
        .ok_or(ProcessError::Rejected)
}
fn oid(value: &str) -> Result<&str, ProcessError> {
    if value.len() == 40
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(value)
    } else {
        Err(ProcessError::Rejected)
    }
}
fn reference(value: &str) -> Result<&str, ProcessError> {
    if value.is_empty()
        || value.len() > 200
        || value.starts_with('-')
        || value.contains("..")
        || !value.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && !s.ends_with('.')
                && !s.ends_with(".lock")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
    {
        return Err(ProcessError::Rejected);
    }
    Ok(value)
}
fn archive_ref(worktree: &str, archive: &str) -> Result<String, ProcessError> {
    let uuid = |v: &str| {
        v.len() == 36
            && v.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
                }
            })
    };
    if !uuid(worktree) || !uuid(archive) {
        return Err(ProcessError::Rejected);
    }
    Ok(format!("refs/musebench/archives/{worktree}/{archive}"))
}
pub(crate) fn run_local_git(
    loc: LocalGitLocation<'_>,
    step: LocalGitStep<'_>,
    deadline: Instant,
    check: impl Fn() -> bool,
) -> Result<(u32, Vec<u8>), ProcessError> {
    let mut args: Vec<String> = ["--no-pager", "--no-replace-objects", "--no-lazy-fetch"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    for option in [
        format!("core.hooksPath={}", path(loc.hooks)?),
        "core.fsmonitor=false".into(),
        "core.untrackedCache=false".into(),
        "core.attributesFile=NUL".into(),
        "core.sshCommand=".into(),
        "credential.helper=".into(),
        "protocol.allow=never".into(),
        "protocol.file.allow=never".into(),
        "submodule.recurse=false".into(),
        "commit.gpgSign=false".into(),
        "gc.auto=0".into(),
        "maintenance.auto=false".into(),
    ] {
        args.extend(["-c".into(), option]);
    }
    args.extend(
        [
            "-C",
            path(loc.root)?,
            "--git-dir",
            path(loc.git)?,
            "--work-tree",
            path(loc.root)?,
        ]
        .map(str::to_owned),
    );
    let private_index = matches!(
        step,
        LocalGitStep::ReadTree(_)
            | LocalGitStep::EmptyIndex
            | LocalGitStep::AddBlob { .. }
            | LocalGitStep::WriteTree
    );
    let private_index = if private_index {
        Some(path(&loc.home.join("index").join("new.index"))?.to_owned())
    } else {
        None
    };
    let mut identity = None;
    let tail: Vec<String> = match step {
        LocalGitStep::PublishReviewed {branch, parent, commit, name, email} => {
            if [name, email].iter().any(|s| s.is_empty() || s.len() > 254
                || s.chars().any(char::is_control) || s.contains(['<','>']))
                || oid(parent)? == oid(commit)? || parent == "0".repeat(40) || commit == "0".repeat(40)
            { return Err(ProcessError::Rejected); }
            identity = Some((name.to_owned(), email.to_owned()));
            vec!["update-ref".into(), "--no-deref".into(), "--create-reflog".into(),
                "-m".into(), "commit: MuseBench local review".into(),
                format!("refs/heads/{}", reference(branch)?), commit.into(), parent.into()]
        }
        LocalGitStep::Config => vec!["config".into(), "--null".into(), "--list".into()],
        LocalGitStep::BranchExists(branch) => vec![
            "show-ref".into(),
            "--verify".into(),
            "--quiet".into(),
            format!("refs/heads/{}", reference(branch)?),
        ],
        LocalGitStep::Resolve(name) => vec![
            "rev-parse".into(),
            "--verify".into(),
            format!("{}^{{commit}}", reference(name)?),
        ],
        LocalGitStep::Tree(commit) => ["ls-tree", "-r", "-z", "--full-tree", oid(commit)?]
            .map(str::to_owned)
            .to_vec(),
        LocalGitStep::Blob(blob) => ["cat-file", "blob", oid(blob)?].map(str::to_owned).to_vec(),
        LocalGitStep::CommitBytes(commit) => ["cat-file", "commit", oid(commit)?].map(str::to_owned).to_vec(),
        LocalGitStep::Inventory => [
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]
        .map(str::to_owned)
        .to_vec(),
        LocalGitStep::Staged => ["ls-files", "--stage", "-z"].map(str::to_owned).to_vec(),
        LocalGitStep::HashFile(file) => {
            if !file.starts_with(loc.root)
                || file
                    .components()
                    .any(|p| matches!(p, std::path::Component::ParentDir))
            {
                return Err(ProcessError::Rejected);
            }
            ["hash-object", "-w", "--no-filters", "--", path(file)?]
                .map(str::to_owned)
                .to_vec()
        }
        LocalGitStep::EmptyIndex => ["read-tree", "--empty"].map(str::to_owned).to_vec(),
        LocalGitStep::AddBlob { mode, blob, name } => {
            if !matches!(mode, "100644" | "100755")
                || name.is_empty()
                || name.len() > 220
                || name.starts_with('-')
                || name.split('/').any(|s| {
                    s.is_empty()
                        || matches!(s, "." | "..")
                        || s.eq_ignore_ascii_case(".git")
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b" _.-()".contains(&b))
                })
            {
                return Err(ProcessError::Rejected);
            }
            [
                "update-index",
                "--add",
                "--cacheinfo",
                mode,
                oid(blob)?,
                name,
            ]
            .map(str::to_owned)
            .to_vec()
        }
        LocalGitStep::WriteTree => vec!["write-tree".into()],
        LocalGitStep::CommitTree { tree, parent } => [
            "commit-tree",
            "--no-gpg-sign",
            oid(tree)?,
            "-p",
            oid(parent)?,
            "-m",
            "MuseBench retained worktree snapshot",
        ]
        .map(str::to_owned)
        .to_vec(),
        LocalGitStep::CommitArchive { tree, parent, index } => [
            "commit-tree",
            "--no-gpg-sign",
            oid(tree)?,
            "-p",
            oid(parent)?,
            "-p",
            oid(index)?,
            "-m",
            "MuseBench retained checkout and index v2",
        ]
        .map(str::to_owned)
        .to_vec(),
        LocalGitStep::ArchivePresent { worktree, archive } => {
            vec![
                "show-ref".into(),
                "--verify".into(),
                "--quiet".into(),
                archive_ref(worktree, archive)?,
            ]
        }
        LocalGitStep::PublishArchive {
            worktree,
            archive,
            commit,
        } => {
            vec![
                "update-ref".into(),
                archive_ref(worktree, archive)?,
                oid(commit)?.into(),
                "0".repeat(40),
            ]
        }
        LocalGitStep::Add {
            branch,
            destination,
            oid: commit,
        } => [
            "worktree",
            "add",
            "--no-checkout",
            "-b",
            reference(branch)?,
            "--",
            path(destination)?,
            oid(commit)?,
        ]
        .map(str::to_owned)
        .to_vec(),
        LocalGitStep::ReadTree(commit) => ["read-tree", oid(commit)?].map(str::to_owned).to_vec(),
    };
    args.extend(tail);
    let command = GitProbe {
        args: args
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(" "),
        home: path(loc.home)?.into(),
        common: path(loc.common)?.into(),
        private_index,
        identity,
        exit: None.into(),
    };
    let (_, bytes) = run_probe(
        loc.image,
        loc.executable,
        loc.cli,
        loc.home,
        deadline,
        check,
        Probe::ManagedGit(&command),
        |_| Ok(()),
    )?;
    Ok((
        command.exit.get().ok_or(ProcessError::CleanupUnknown)?,
        bytes.to_vec(),
    ))
}

#[cfg(all(test, windows))]
mod path_identity_tests {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

    #[test]
    fn git_path_rejects_lossy_and_relative_names() {
        let malformed = PathBuf::from(OsString::from_wide(&[
            b'C' as u16, b':' as u16, b'\\' as u16, 0xd800,
        ]));
        assert!(path(&malformed).is_err());
        assert!(path(Path::new("relative")).is_err());
        assert!(path(Path::new(concat!("C:/fixture/caf", "\u{e9}"))).is_ok());
        assert!(path(Path::new(r"C:\fixture\")).is_err());
    }
}
