// Picker metadata only. These values never grant authority to open, archive,
// restore or edit a checkout. The corresponding operations recheck their proofs.
struct ChatInventory {
    projects: Vec<Value>,
    counts: std::collections::BTreeMap<String, usize>,
}

impl ChatInventory {
    fn from_app(app: &Value) -> Option<Self> {
        let projects = app["projects"].as_array()?;
        let mut counts = std::collections::BTreeMap::new();
        for project in projects {
            let id = project["id"].as_str()?;
            let path = project["root"].as_str()?;
            if !valid_id(id) || path.is_empty() || counts.insert(id.to_owned(), 0usize).is_some() {
                return None;
            }
        }
        let mut tasks = BTreeSet::new();
        for task in app["tasks"].as_array()? {
            let id = task["id"].as_str()?;
            if !valid_id(id) || !tasks.insert(id) { return None; }
            // Match the full sidebar catalog, not its currently visible page.
            *counts.get_mut(task["projectId"].as_str()?)? += 1;
        }
        Some(Self { projects: projects.clone(), counts })
    }

    fn listed(&self, record: &Value) -> Option<usize> {
        let path = record["path"].as_str()?.replace('/', "\\").to_lowercase();
        let mut candidates = self.projects.iter().filter(|p| {
            p["worktree"]["id"] == record["id"]
                || p["root"].as_str().is_some_and(|root| root.replace('/', "\\").to_lowercase() == path)
        });
        let project = candidates.next()?;
        if candidates.next().is_some() || !managed_checkout::registered_project(project, record) {
            return None;
        }
        self.counts.get(project["id"].as_str()?).copied()
    }
}

fn marker_present<T>(marker: Result<Option<T>>) -> Option<bool> {
    marker.ok().map(|entry| entry.is_some())
}

fn checkout_oid(raw: &str) -> Option<&str> {
    (git_create::hash(raw) && raw.bytes().any(|b| b != b'0')).then_some(raw)
}

fn metadata_line(file: &File) -> Option<String> {
    let raw = String::from_utf8(bounded_bytes(file, 8192).ok()?).ok()?;
    let line = raw.strip_suffix("\r\n").or_else(|| raw.strip_suffix('\n')).unwrap_or(&raw);
    (!line.is_empty() && !line.chars().any(char::is_control)).then(||line.to_owned())
}

fn packed_branch_oid(common:&File, branch:&str, parent:&File, missing:&str, regular:bool) -> Option<String> {
    let packed=optional_leaf(common,"packed-refs",true).ok()??;
    let text=String::from_utf8(bounded_bytes(&packed,2*1024*1024).ok()?).ok()?;
    let wanted=format!("refs/heads/{branch}");
    let mut hits=text.lines().filter_map(|line|line.split_once(' ')).filter(|(_,name)|*name==wanted);
    let oid=checkout_oid(hits.next()?.0)?;
    if hits.next().is_some() || optional_leaf(parent,missing,regular).ok()?.is_some() { return None; }
    Some(oid.to_owned())
}

fn source_branch_oid(common: &File, branch: &str) -> Option<String> {
    // Only the validated, local refs/heads namespace is eligible.
    if !git_create::branch(branch) {return None;}
    let Some(refs)=optional_leaf(common,"refs",false).ok()? else {
        return packed_branch_oid(common,branch,common,"refs",false);
    };
    let mut held = vec![refs];
    let Some(heads)=optional_leaf(held.last()?,"heads",false).ok()? else {
        return packed_branch_oid(common,branch,held.last()?,"heads",false);
    };
    held.push(heads);
    let mut parts = branch.split('/').peekable();
    while let Some(part) = parts.next() {
        let parent = held.last()?;
        let last = parts.peek().is_none();
        if let Some(file) = optional_leaf(parent, part, last).ok()? {
            if last {
                let suffix = format!("\\refs\\heads\\{}", branch.replace('/', "\\"));
                if !normalized_path(&file, 0).ok()?.ends_with(suffix.as_str()) {
                    return None;
                }
                return checkout_oid(&metadata_line(&file)?).map(str::to_owned);
            }
            held.push(file);
        } else {
            return packed_branch_oid(common,branch,parent,part,last);
        }
    }
    None
}

fn observed_local_branch(line:&str) -> Option<&str> {
    line.strip_prefix("ref: refs/heads/").filter(|b|git_create::branch(b))
}

// Read-only detail for an already ownership-checked, blocked checkout. The
// held HEAD is only used for a notice; it does not grant checkout authority.
fn blocked_ref_detail(common:&File, head:&File, notice:String, deadline:Instant) -> String {
    if Instant::now() >= deadline { return notice; }
    let Some(line)=metadata_line(head) else { return notice; };
    let Some(branch)=observed_local_branch(&line) else { return notice; };
    let oid=source_branch_oid(common,branch);
    if Instant::now() >= deadline { return notice; }
    match oid {
        Some(oid)=>format!("{notice} · Observed local ref commit: {oid}."),
        None=>format!("{notice} · Observed local ref commit unknown."),
    }
}

fn source_checkout(common: &File, link: Option<&managed_checkout::ManagedCheckout>) -> Option<String> {
    if let Some(proof) = link {
        let branch = proof.record()["branch"].as_str()?;
        return Some(format!("{branch} · {}", checkout_oid(&proof.head)?));
    }
    if optional_leaf(common, "commondir", true).ok()?.is_some() {return None;}
    let head = optional_leaf(common, "HEAD", true).ok()??;
    let line = metadata_line(&head)?;
    if let Some(oid) = checkout_oid(&line) {
        return Some(format!("Detached HEAD · {oid}"));
    }
    let branch = line.strip_prefix("ref: refs/heads/").filter(|b| git_create::branch(b))?;
    let oid = source_branch_oid(common, branch).unwrap_or_else(|| "commit unknown".into());
    Some(format!("HEAD names {branch} · {oid}"))
}

#[cfg(test)]
mod worktree_metadata_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn worktree_metadata_counts_only_matching_registered_projects() {
        let link = json!({"id":"one","sourceRoot":"base","branch":"topic","base":"main"});
        let mut record = link.clone();
        record["path"] = json!("C:/managed/one");
        let mut app = json!({"projects":[
            {"id":"p","root":"C:/managed/one","worktree":link},
            {"id":"q","root":"C:/other"}],
            "tasks":[{"id":"a","projectId":"p"},{"id":"b","projectId":"p","archived":true},
                     {"id":"c","projectId":"q"}]});
        assert_eq!(ChatInventory::from_app(&app).unwrap().listed(&record),Some(2));
        app["tasks"] = json!([]);
        assert_eq!(ChatInventory::from_app(&app).unwrap().listed(&record),Some(0));
        app["projects"][1]["root"] = json!("c:/managed/ONE");
        assert_eq!(ChatInventory::from_app(&app).unwrap().listed(&record),None);
        app["projects"][1]["root"] = json!("C:/other");
        app["projects"][0]["worktree"]["branch"] = json!("other");
        assert_eq!(ChatInventory::from_app(&app).unwrap().listed(&record),None);
        app["tasks"] = json!([{"id":"a","projectId":"p"},{"id":"a","projectId":"q"}]);
        assert!(ChatInventory::from_app(&app).is_none());
    }

    #[::core::prelude::v1::test]
    fn worktree_metadata_distinguishes_missing_and_unreadable_locks() {
        assert_eq!(marker_present(Ok(Some(()))), Some(true));
        assert_eq!(marker_present::<()>(Ok(None)), Some(false));
        assert_eq!(marker_present::<()>(Err(Unsupported)), None);
    }

    #[::core::prelude::v1::test]
    fn packed_ref_metadata_works_when_loose_ref_directories_are_absent() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut nonce=[0u8;16]; getrandom::fill(&mut nonce).unwrap();
        let path=std::env::temp_dir().join(format!("muse-ref-{:032x}",u128::from_be_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        let oid="a".repeat(40);
        std::fs::write(path.join("packed-refs"),format!("{oid} refs/heads/topic/one\n")).unwrap();
        let common=std::fs::OpenOptions::new().read(true).custom_flags(0x02000000).open(&path).unwrap();
        assert_eq!(source_branch_oid(&common,"topic/one"),Some(oid.clone()));
        std::fs::create_dir(path.join("refs")).unwrap();
        assert_eq!(source_branch_oid(&common,"topic/one"),Some(oid.clone()));
        std::fs::create_dir(path.join("refs/heads")).unwrap();
        assert_eq!(source_branch_oid(&common,"topic/one"),Some(oid));
        assert_eq!(source_branch_oid(&common,"../bad"),None);
        drop(common);
        std::fs::remove_file(path.join("packed-refs")).unwrap();
        std::fs::remove_dir(path.join("refs/heads")).unwrap();
        std::fs::remove_dir(path.join("refs")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[::core::prelude::v1::test]
    fn blocked_ref_detail_only_accepts_safe_local_heads() {
        assert_eq!(observed_local_branch("ref: refs/heads/topic/one"), Some("topic/one"));
        for raw in ["ref: refs/remotes/origin/main", "ref: refs/heads/../secret", "ref: refs/heads/main\nother", "a"] {
            assert_eq!(observed_local_branch(raw), None);
        }
    }

    #[::core::prelude::v1::test]
    fn worktree_metadata_rejects_invalid_heads() {
        assert!(checkout_oid(&"a".repeat(40)).is_some());
        for raw in ["HEAD","0000000000000000000000000000000000000000","aa\nbb"] {
            assert!(checkout_oid(raw).is_none());
        }
    }
}
