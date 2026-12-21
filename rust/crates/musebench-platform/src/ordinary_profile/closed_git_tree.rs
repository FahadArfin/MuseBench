use super::*;
pub(super) struct GitRepository {
    pub workspace: OrdinaryModelWorkspace,
    pub root: PathBuf,
    pub common: File,
    pub common_path: PathBuf,
    held: Vec<File>,
    absent: Vec<(File, String)>,
}
fn checked_config(bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    let mut section = "";
    let mut format = false;
    let mut bare = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.ends_with('\\') || line.contains('\0') {
            return Err(Unsupported);
        }
        if let Some(header) = line.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            section = header.split_ascii_whitespace().next().ok_or(Unsupported)?;
            if ![
                "core", "user", "branch", "remote", "init", "gc", "pack", "fetch", "push", "pull",
            ]
            .contains(&section)
            {
                return Err(Unsupported);
            }
            continue;
        }
        let (key, val) = line.split_once('=').ok_or(Unsupported)?;
        let k = key.trim().to_ascii_lowercase();
        let v = val.trim();
        if section == "core" {
            match k.as_str() {
                "repositoryformatversion" if v == "0" => format = true,
                "bare" if v.eq_ignore_ascii_case("false") => bare = true,
                "ignorecase" | "symlinks" | "autocrlf" | "filemode" | "logallrefupdates"
                | "longpaths" | "safecrlf" | "precomposeunicode" => {
                    if !["true", "false"].contains(&v.to_ascii_lowercase().as_str())
                        || ["autocrlf", "symlinks"].contains(&k.as_str())
                            && !v.eq_ignore_ascii_case("false")
                    {
                        return Err(Unsupported);
                    }
                }
                _ => return Err(Unsupported),
            }
        } else if !matches!(
            (section, k.as_str()),
            ("user", "name" | "email")
                | ("branch", "remote" | "merge")
                | ("remote", "url" | "fetch")
                | ("init", "defaultbranch")
                | ("gc", "auto")
                | ("pack", "threads")
                | ("fetch", "prune")
                | ("push", "default")
                | ("pull", "rebase")
        ) {
            return Err(Unsupported);
        }
    }
    if !bare || !format {
        return Err(Unsupported);
    }
    Ok(())
}
fn path_of(file: &File) -> Result<PathBuf> {
    dos_path(&normalized_path(file, 0)?)
}
fn dos_path(path: &str) -> Result<PathBuf> {
    let tail = path.strip_prefix(r"\\?\").ok_or(Unsupported)?;
    // A DOS-volume handle uses \\?\C:\..., whereas a network handle
    // uses \\?\UNC\server\share\... and needs the leading UNC slashes.
    Ok(if let Some(unc) = tail.strip_prefix(r"UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(tail)
    })
}

#[cfg(test)]
#[test]
fn held_git_path_preserves_unc_root() {
    assert_eq!(dos_path(r"\\?\UNC\server\share\repo").unwrap(), PathBuf::from(r"\\server\share\repo"));
    assert_eq!(dos_path(r"\\?\C:\repo").unwrap(), PathBuf::from(r"C:\repo"));
    assert!(dos_path(r"C:\repo").is_err());
}
impl GitRepository {
    pub fn open(roots: &OrdinarySourceRoots, root: &str, deadline: Instant) -> Result<Self> {
        let workspace = roots.hold_project_workspace(root)?;
        let source = source::held_checkout_root(roots, &workspace)?;
        let common = open_render_directory(&source, ".git", false)?;
        check_directory(&common)?;
        let common_path = path_of(&common)?;
        let top = path_of(&source)?;
        if top != Path::new(root) {
            return Err(Stale);
        }
        let mut repo = Self {
            workspace,
            root: top,
            common_path,
            common,
            held: vec![source],
            absent: Vec::new(),
        };
        hold_metadata(
            repo.common.try_clone().map_err(|_| Stale)?,
            &mut repo.held,
            0,
            deadline,
        )?;
        for name in ["commondir", "config.worktree"] {
            if optional_leaf(&repo.common, name, true)?.is_some() {
                return Err(Unsupported);
            }
            repo.absent
                .push((repo.common.try_clone().map_err(|_| Stale)?, name.into()));
        }
        let config = optional_leaf(&repo.common, "config", true)?.ok_or(Unsupported)?;
        checked_config(&bounded_bytes(&config, 65536)?)?;
        for (dir, parent, name) in [
            ("info", None, "attributes"),
            ("objects", Some("info"), "alternates"),
            ("objects", Some("info"), "http-alternates"),
        ] {
            let Some(mut base) = optional_leaf(&repo.common, dir, false)? else {
                repo.absent
                    .push((repo.common.try_clone().map_err(|_| Stale)?, dir.into()));
                continue;
            };
            if let Some(child) = parent {
                let Some(next) = optional_leaf(&base, child, false)? else {
                    repo.absent.push((base, child.into()));
                    continue;
                };
                base = next;
            }
            if let Some(file) = optional_leaf(&base, name, true)? {
                if file.metadata().map_err(|_| Stale)?.len() != 0 {
                    return Err(Unsupported);
                }
                repo.held.push(file);
            } else {
                repo.absent.push((base, name.into()));
            }
        }
        repo.verify(roots)?;
        Ok(repo)
    }
    pub fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        roots.check_project_workspace(&self.workspace)?;
        for (parent, name) in &self.absent {
            // Checking either kind is deliberate: an unexpected directory is an invalid file as well.
            if optional_leaf(parent, name, true)?.is_some() {
                return Err(Stale);
            }
        }
        Ok(())
    }
}
pub(super) fn hold_metadata(
    dir: File,
    held: &mut Vec<File>,
    depth: usize,
    deadline: Instant,
) -> Result<()> {
    if depth > 24 {
        return Err(Unsupported);
    }
    for entry in std::fs::read_dir(path_of(&dir)?).map_err(|_| Unsupported)? {
        if Instant::now() >= deadline || held.len() >= 8192 {
            return Err(Unsupported);
        }
        let entry = entry.map_err(|_| Stale)?;
        let name = entry.file_name().into_string().map_err(|_| Unsupported)?;
        if name.contains(['\\', '/', ':', '\0'])
            || name.ends_with(".lock")
            || name.eq_ignore_ascii_case("config.worktree")
        {
            return Err(Unsupported);
        }
        let kind = entry.file_type().map_err(|_| Stale)?;
        if !kind.is_file() && !kind.is_dir() {
            return Err(Unsupported);
        }
        // Pin metadata directories against rename while letting the reviewed
        // Git transaction create new sibling refs and its own lock files.
        let file = if kind.is_dir() {
            let f = open_render_directory(&dir, &name, false)?;
            check_directory(&f)?;
            f
        } else {
            optional_leaf(&dir, &name, true)?.ok_or(Stale)?
        };
        if kind.is_dir() {
            hold_metadata(file, held, depth + 1, deadline)?;
        } else {
            held.push(file);
        }
    }
    held.push(dir);
    Ok(())
}

pub(super) struct TreeFile {
    pub path: String,
    pub oid: String,
    pub mode: u32,
    pub bytes: Vec<u8>,
}
pub(super) fn safe_component(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    !p.is_empty()
        && p.len() <= 200
        && !p.ends_with(['.', ' '])
        && !matches!(
            lower.as_str(),
            "." | ".." | ".git" | ".gitmodules" | ".gitattributes"
        )
        && !lower.starts_with("git~")
        && !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !(stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _.-()".contains(&b))
}
pub(super) fn raw_tree(
    raw: &[u8],
    mut blob: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Vec<TreeFile>> {
    if !raw.is_empty() && !raw.ends_with(b"\0") {
        return Err(Unsupported);
    }
    let mut seen: std::collections::BTreeMap<String, (String, bool)> =
        std::collections::BTreeMap::new();
    let mut files = Vec::new();
    let mut total = 0;
    for row in raw.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        let meta = std::str::from_utf8(row).map_err(|_| Unsupported)?;
        let (header, path) = meta.split_once('\t').ok_or(Unsupported)?;
        if files.len() >= 256 || path.len() > 220 || !path.split('/').all(safe_component) {
            return Err(Unsupported);
        }
        let parts: Vec<_> = header.split(' ').collect();
        let [mode, kind, oid] = parts.as_slice() else {
            return Err(Unsupported);
        };
        if !matches!(*mode, "100644" | "100755") || *kind != "blob" || !hash(oid) {
            return Err(Unsupported);
        }
        let mut prefix = String::new();
        let mut names = path.split('/').peekable();
        while let Some(p) = names.next() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(p);
            let directory = names.peek().is_some();
            let key = prefix.to_ascii_lowercase();
            if let Some((saved, was_dir)) = seen.get(&key) {
                if *saved != prefix || !*was_dir || !directory {
                    return Err(Unsupported);
                }
            } else {
                seen.insert(key, (prefix.clone(), directory));
            }
        }
        let bytes = blob(oid)?;
        total += bytes.len();
        if bytes.len() > 1048576 || total > 16 * 1024 * 1024 {
            return Err(Unsupported);
        }
        let mut h = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
        h.update(format!("blob {}\0", bytes.len()).as_bytes());
        h.update(&bytes);
        let actual = h
            .finish()
            .as_ref()
            .iter()
            .map(|c| format!("{c:02x}"))
            .collect::<String>();
        if actual != *oid {
            return Err(Stale);
        }
        files.push(TreeFile {
            path: path.to_owned(),
            oid: (*oid).into(),
            mode: if *mode == "100755" {
                0o100755
            } else {
                0o100644
            },
            bytes,
        });
    }
    Ok(files)
}

pub(super) fn validate_index(index: &[u8], files: &[TreeFile]) -> Result<()> {
    let end = index
        .len()
        .checked_sub(20)
        .filter(|n| *n >= 12)
        .ok_or(Unsupported)?;
    if &index[..8] != b"DIRC\0\0\0\x02"
        || ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &index[..end]).as_ref()
            != &index[end..]
    {
        return Err(Unsupported);
    }
    let n = u32::from_be_bytes(index[8..12].try_into().unwrap()) as usize;
    if n != files.len() {
        return Err(Stale);
    }
    let mut cursor = 12;
    for file in files {
        let row = index
            .get(cursor..end)
            .filter(|r| r.len() >= 63)
            .ok_or(Unsupported)?;
        let len = u16::from_be_bytes([row[60], row[61]]) as usize;
        let oid = row[40..60]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if len != file.path.len()
            || row.get(62..62 + len) != Some(file.path.as_bytes())
            || row.get(62 + len) != Some(&0)
            || oid != file.oid
            || u32::from_be_bytes(row[24..28].try_into().unwrap()) != file.mode
        {
            return Err(Stale);
        }
        cursor += (63 + len).next_multiple_of(8);
    }
    while cursor < end {
        let heading = index
            .get(cursor..cursor + 8)
            .filter(|_| cursor + 8 <= end)
            .ok_or(Unsupported)?;
        if &heading[..4] != b"TREE" {
            return Err(Unsupported);
        }
        cursor += 8 + u32::from_be_bytes(heading[4..].try_into().unwrap()) as usize;
        if cursor > end {
            return Err(Unsupported);
        }
    }
    if cursor != end {
        return Err(Unsupported);
    }
    Ok(())
}
