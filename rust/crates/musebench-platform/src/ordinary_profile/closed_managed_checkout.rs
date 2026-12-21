use super::*;

// The identifiers used by the original controller are a UUID and the SHA-256
// of Node's canonical drive spelling of the Git common directory.
pub(super) struct ManagedCheckout {
    pub(super) common: File,
    pub(super) admin: File,
    record: Value,
    pub(super) head: String,
    source: OrdinaryModelWorkspace,
    checkout: OrdinaryModelWorkspace,
    _holds: Vec<File>,
    missing_loose: Option<(File, String, bool)>,
}
fn dos(file: &File) -> Result<String> {
    normalized_path(file, 0)?
        .strip_prefix(r"\\?\")
        .map(str::to_owned)
        .ok_or(Unsupported)
}
fn leaf(dir: &File, name: &str, regular: bool) -> Result<File> {
    optional_leaf(dir, name, regular)?.ok_or(Stale)
}
fn utf8(file: &File, limit: usize) -> Result<String> {
    String::from_utf8(bounded_bytes(file, limit)?).map_err(|_| Unsupported)
}
fn git_line(file: &File) -> Result<String> {
    let text = utf8(file, 8192)?;
    let value = text.trim_end_matches(['\r', '\n']);
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(Unsupported);
    }
    Ok(value.to_owned())
}
fn safe_branch(value: &str) -> bool {
    value.len() <= 100
        && !value.starts_with('-')
        && !value.contains("..")
        && value.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
}
pub(super) fn registered_project(project: &Value, record: &Value) -> bool {
    let link = &project["worktree"];
    link.is_object()
        && project["root"] == record["path"]
        && ["id", "sourceRoot", "branch", "base"]
            .iter()
            .all(|key| link[*key] == record[*key])
}
// A mismatched HEAD can explain why a row is unavailable, but must never
// become a ManagedCheckout or confer authority to open or modify the checkout.
pub(super) enum Inspection {
    Verified(ManagedCheckout),
    Blocked { common: File, record: Value, notice: String, head: File },
}

fn branch_notice(saved: &str, head: &str) -> Option<String> {
    let observed = if let Some(actual) = head.strip_prefix("ref: refs/heads/").filter(|b| safe_branch(b)) {
        if actual == saved {
            return None;
        }
        format!("HEAD named {actual}")
    } else if head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()) && head.bytes().any(|b| b != b'0') {
        format!("HEAD was detached at {head}")
    } else {
        "the checked-out branch could not be verified".to_owned()
    };
    Some(format!("Checkout unavailable · Saved branch {saved} · At last check, {observed}."))
}

impl ManagedCheckout {
    pub(super) fn open(roots: &OrdinarySourceRoots, location: &str) -> Result<Self> {
        Self::open_for_creation(roots,location,false)
    }
    pub(super) fn open_for_creation(roots:&OrdinarySourceRoots,location:&str,creating:bool)->Result<Self>{
        match Self::inspect_head(roots, location, creating)? {
            Inspection::Verified(proof) => Ok(proof),
            Inspection::Blocked { .. } => Err(Stale),
        }
    }
    pub(super) fn inspect_head(roots: &OrdinarySourceRoots, location: &str, creating: bool) -> Result<Inspection> {
        let checkout = roots.hold_project_workspace(location)?;
        let dir = checkout.held.last().ok_or(Unsupported)?;
        let path = dos(&dir.file)?;
        let p = Path::new(&path);
        let id = p
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| {
                s.len() == 36
                    && s.bytes().enumerate().all(|(i, c)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            c == b'-'
                        } else {
                            c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
                        }
                    })
            })
            .ok_or(Unsupported)?;
        let container = p.parent().ok_or(Unsupported)?;
        let key = container
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Unsupported)?;
        if key.len() != 64
            || !key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Unsupported);
        }
        let storage = container.parent().ok_or(Unsupported)?;
        let mut record_parent = None;
        // Old profiles stored their inventory in data/worktrees, newer profiles
        // in projects/worktrees. The checkout itself must still be admitted.
        for parent in &roots.handles.directories[..=2] {
            if Path::new(&dos(&parent.file)?).join("worktrees") != storage {
                continue;
            }
            let holder = leaf(&parent.file, "worktrees", false)?;
            let group = leaf(&holder, key, false)?;
            let dest = leaf(&group, id, false)?;
            if file_identity(&dest)? != dir.facts.identity {
                return Err(Stale);
            }
            record_parent = Some((holder, group));
            break;
        }
        let (holder, group) = record_parent.ok_or(Unsupported)?;
        let record_file = leaf(&group, &format!("{id}.json"), true)?;
        let record: Value = musebench_core::work::source_transfer::parse_unique_json(&bounded_bytes(&record_file, 32 * 1024)?)
            .ok_or(Unsupported)?;
        let branch = record["branch"]
            .as_str()
            .filter(|v| safe_branch(v))
            .ok_or(Unsupported)?;
        if record["id"] != id
            || record["path"] != path
            || !(matches!(record["status"].as_str(), Some("ready" | "archived")) || creating && record["status"]=="creating")
            || record["base"]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 200 || s.chars().any(char::is_control))
            || record["commit"]
                .as_str()
                .is_none_or(|s| s.len() != 40 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Unsupported);
        }
        let root = record["sourceRoot"].as_str().ok_or(Unsupported)?;
        let source = roots.hold_project_workspace(root)?;
        let source_dir = source
            .held
            .last()
            .map(|d| &d.file)
            .or_else(|| {
                roots.handles.directories[1..=2]
                    .iter()
                    .find(|d| dos(&d.file).ok().as_deref() == Some(root))
                    .map(|d| &d.file)
            })
            .ok_or(Unsupported)?;
        if dos(source_dir)? != root || p.starts_with(root) {
            return Err(Unsupported);
        }
        let common = leaf(source_dir, ".git", false)?;
        let common_path = dos(&common)?;
        if format!("{:x}", Sha256::digest(common_path.as_bytes())) != key {
            return Err(Stale);
        }
        let admins = leaf(&common, "worktrees", false)?;
        let admin = open_render_directory(&admins, id, false)?;
        check_directory(&admin)?;
        let pointer = leaf(&dir.file, ".git", true)?;
        let back = leaf(&admin, "gitdir", true)?;
        let common_ref = leaf(&admin, "commondir", true)?;
        let head = leaf(&admin, "HEAD", true)?;
        if git_line(&pointer)?.replace('/', r"\") != format!("gitdir: {}", dos(&admin)?)
            || git_line(&back)?.replace('/', r"\") != format!(r"{path}\.git")
            || git_line(&common_ref)?.replace('/', r"\") != r"..\.."
        {
            return Err(Stale);
        }
        if let Some(notice) = branch_notice(branch, &git_line(&head)?) {
            roots.check_project_workspace(&source)?;
            roots.check_project_workspace(&checkout)?;
            return Ok(Inspection::Blocked { common, record, notice, head });
        }
        // Resolve local refs without interpreting Git commands or following paths from pointers.
        let refs = leaf(&common, "refs", false)?;
        // Git publishes a sibling branch by renaming its new lock file.
        // Allow that directory operation while denying directory replacement.
        // The selected ref file itself stays read-shared only.
        let heads = open_render_directory(&refs, "heads", false)?;
        check_directory(&heads)?;
        let mut holds = vec![
            holder,
            group,
            record_file,
            admins,
            pointer,
            back,
            common_ref,
            head,
            refs,
            heads,
        ];
        let mut current_head = None;
        let mut missing_loose = None;
        let mut parts = branch.split('/').peekable();
        while let Some(part) = parts.next() {
            let parent = holds.last().ok_or(Unsupported)?;
            let regular = parts.peek().is_none();
            let child = if regular {
                optional_leaf(parent, part, true)?
            } else {
                match open_render_directory(parent, part, false) {
                    Ok(dir) => {
                        check_directory(&dir)?;
                        Some(dir)
                    }
                    Err(ProfileError::MissingEntry) => None,
                    Err(error) => return Err(error.into()),
                }
            };
            let Some(file) = child else {
                // A loose ref supersedes its packed entry, including when an
                // absent directory is created while the picker is displayed.
                missing_loose =
                    Some((parent.try_clone().map_err(|_| Stale)?, part.into(), regular));
                let packed = leaf(&common, "packed-refs", true)?;
                let bytes = utf8(&packed, 2 * 1024 * 1024)?;
                let wanted = format!("refs/heads/{branch}");
                let mut found = bytes
                    .lines()
                    .filter_map(|line| line.split_once(' '))
                    .filter(|(_, r)| *r == wanted);
                let (oid, _) = found.next().ok_or(Stale)?;
                if found.next().is_some() {
                    return Err(Stale);
                }
                current_head = Some(oid.to_owned());
                holds.push(packed);
                break;
            };
            if regular {
                current_head = Some(git_line(&file)?);
            }
            holds.push(file);
        }
        let current_head = current_head
            .filter(|s| {
                s.len() == 40
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or(Unsupported)?;
        let value = Self {
            common,
            admin,
            source,
            checkout,
            record,
            head: current_head,
            _holds: holds,
            missing_loose,
        };
        value.verify(roots)?;
        Ok(Inspection::Verified(value))
    }
    pub(super) fn record(&self) -> &Value {
        &self.record
    }
    // A reviewed compare-and-swap must let Git rename only the exact loose tip.
    // Keep the workspace, branch directories, HEAD and registration leased.
    pub(super) fn release_loose_tip(&mut self, branch: &str) -> Result<()> {
        if self.missing_loose.is_some() || self.record["branch"].as_str() != Some(branch) {
            return Err(Unsupported);
        }
        let tip = self._holds.last().ok_or(Stale)?;
        let expected = Path::new(&dos(&self.common)?).join("refs").join("heads").join(branch);
        if Path::new(&dos(tip)?) != expected || git_line(tip)? != self.head {
            return Err(Stale);
        }
        self._holds.pop();
        Ok(())
    }

    pub(super) fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        roots.check_project_workspace(&self.source)?;
        roots.check_project_workspace(&self.checkout)?;
        if let Some((parent, name, regular)) = &self.missing_loose {
            if optional_leaf(parent, name, *regular)?.is_some() {
                return Err(Stale);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod branch_notice_tests {
    use super::branch_notice;

    #[::core::prelude::v1::test]
    fn compares_exact_local_branches_and_never_echoes_unsupported_refs() {
        let saved = "topic/one";
        assert_eq!(branch_notice(saved, "ref: refs/heads/topic/one"), None);
        let changed = branch_notice(saved, "ref: refs/heads/topic/One").unwrap();
        assert!(changed.contains(saved) && changed.contains("HEAD named topic/One"));
        let detached = branch_notice(saved, &"a".repeat(40)).unwrap();
        assert!(detached.contains(&format!("detached at {}", "a".repeat(40))));
        for invalid in ["", "ref: refs/remotes/origin/main", "ref: refs/heads/../secret",
                        "ref: refs/heads/topic/one\nextra", "0000000000000000000000000000000000000000"] {
            assert!(branch_notice(saved, invalid).unwrap().ends_with("could not be verified."));
        }
    }
}
