use super::*;
use std::collections::BTreeMap;
use std::io::Read;

fn excluded(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        ".git"
            | ".venv"
            | "venv"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | "node_modules"
            | "dist"
            | "build"
            | "out"
            | "coverage"
            | ".next"
            | ".nuxt"
            | ".cache"
            | ".vite"
            | ".turbo"
            | "release"
            | "target"
            | "vendor"
            | ".ssh"
            | ".aws"
            | ".azure"
            | ".gnupg"
            | ".kube"
            | ".credentials"
            | ".secrets"
            | "secrets"
            | "credentials"
            | ".npmrc"
            | ".pypirc"
            | ".netrc"
            | "_netrc"
            | ".git-credentials"
            | "id_rsa"
            | "id_ed25519"
            | "service-account.json"
    ) || n.starts_with(".env")
        || n.starts_with("credentials.")
        || [".pem", ".key", ".p12", ".pfx", ".keystore"]
            .iter()
            .any(|ext| n.ends_with(ext))
}
fn names(parent: &File, root: bool, deadline: Instant) -> Result<BTreeMap<String, bool>> {
    let mut names = BTreeMap::new();
    for entry in std::fs::read_dir(normalized_path(parent, 1)?).map_err(|_| Unsupported)? {
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        let entry = entry.map_err(|_| Unsupported)?;
        let name = entry.file_name().into_string().map_err(|_| Unsupported)?;
        if root && name.eq_ignore_ascii_case(".git") {
            return Err(Unsupported);
        }
        if excluded(&name) {
            continue;
        }
        let kind = entry.file_type().map_err(|_| Unsupported)?;
        if names.len() >= 256
            || name.contains(['\\', '/', ':', '\0'])
            || !(kind.is_dir() || kind.is_file())
            || names.insert(name, kind.is_dir()).is_some()
        {
            return Err(Unsupported);
        }
    }
    Ok(names)
}
fn contents(parent: &File, name: &str, max: usize) -> Result<(File, Vec<u8>)> {
    let mut file = nt_open_shared(Some(parent), name, false, true, Some(1))?;
    check_regular(&file, file_identity(&file)?)?;
    let size = file.metadata().map_err(|_| Unsupported)?.len();
    if size > max as u64 {
        return Err(Unsupported);
    }
    let mut bytes = vec![0; size as usize];
    file.read_exact(&mut bytes).map_err(|_| Stale)?;
    Ok((file, bytes))
}
fn held_root(roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace) -> Result<File> {
    Ok(if let Some(dir) = workspace.held.last() {
        dir.file.try_clone().map_err(|_| Stale)?
    } else {
        let mut matching = None;
        for dir in &roots.handles.directories[1..=2] {
            if same_path(
                workspace.cwd.to_str().ok_or(Unsupported)?,
                &normalized_path(&dir.file, 0)?,
            ) {
                matching = Some(dir.file.try_clone().map_err(|_| Stale)?);
            }
        }
        matching.ok_or(Stale)?
    })
}
