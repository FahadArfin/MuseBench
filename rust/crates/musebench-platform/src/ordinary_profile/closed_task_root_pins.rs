use ordinary_appearance_store::task_root_pins as pin_store;

fn fingerprint(project: &str, path: &str, id: Identity, worktree: &Value) -> Result<String> {
    let parts = (project, path, id.volume, id.file, worktree);
    let bytes = serde_json::to_vec(&parts).map_err(|_| Unsupported)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn pin_revision(anchor: &str, raw: Option<&str>) -> String {
    let mut hash = Sha256::new();
    hash.update(anchor.as_bytes());
    hash.update([0]);
    hash.update(raw.unwrap_or_default().as_bytes());
    format!("{:x}", hash.finalize())
}

type Entries = Vec<(String, String)>;
fn parse_pins(raw: Option<&str>, owner: &str) -> Result<Option<(String, Entries)>> {
    let Some(raw) = raw else { return Ok(None) };
    let (anchor, entries): (String, Entries) = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    let digest = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let mut seen = BTreeSet::new();
    if !digest(&anchor) || entries.is_empty() || entries.len() > 5 ||
        entries.iter().any(|(id, hash)| !valid_id(id) || id == owner || !seen.insert(id.clone()) || !digest(hash)) {
        return Err(Unsupported);
    }
    Ok(Some((anchor, entries)))
}

enum PinEdit<'a> {
    Add(&'a str),
    Remove(&'a str),
    ForgetUnavailable(&'a [String]),
    Clear,
}

impl TaskRootChanges {
    pub fn read_pins(
        profile: Arc<OrdinaryProfile>, owner: &str, task: &str, deadline: Instant,
    ) -> Result<(Vec<Self>, String, usize)> {
        Self::pins(profile, owner, task, None, deadline)
    }

    // A missing project is the explicit "unpin all" action.
    pub fn set_pin(
        profile: Arc<OrdinaryProfile>, owner: &str, task: &str, expected: &str,
        project: Option<&str>, pinned: bool, deadline: Instant,
    ) -> Result<(Vec<Self>, String, usize)> {
        let edit = match (project, pinned) {
            (Some(id), true) => PinEdit::Add(id),
            (Some(id), false) => PinEdit::Remove(id),
            (None, false) => PinEdit::Clear,
            _ => return Err(Unsupported),
        };
        Self::pins(profile, owner, task, Some((expected, edit)), deadline)
    }

    pub fn forget_unavailable(
        profile: Arc<OrdinaryProfile>, owner: &str, task: &str, expected: &str,
        verified: &[String], deadline: Instant,
    ) -> Result<(Vec<Self>, String, usize)> {
        Self::pins(profile, owner, task, Some((expected, PinEdit::ForgetUnavailable(verified))), deadline)
    }

    fn pins(
        profile: Arc<OrdinaryProfile>, owner: &str, task: &str,
        edit: Option<(&str, PinEdit<'_>)>, deadline: Instant,
    ) -> Result<(Vec<Self>, String, usize)> {
        let lookup = |id: &str| Self::read_root(profile.clone(), owner, task, id, None, false, deadline);
        let active = lookup(owner)?;
        let raw = pin_store::observe(profile.clone(), owner, task).map_err(|_| Unsupported)?;
        let revision = pin_revision(&active.fingerprint, raw.as_deref());
        let mut entries = match parse_pins(raw.as_deref(), owner)? {
            None => Vec::new(),
            Some((anchor, entries)) if anchor == active.fingerprint => entries,
            Some((_, entries)) => {
                // Never bind a moved or replaced primary project to old pins.
                if !matches!(&edit, Some((_, PinEdit::Clear))) {
                    if edit.is_some() {return Err(Stale);}
                    return Ok((vec![active], revision, entries.len()));
                }
                Vec::new()
            }
        };
        let mut rows = vec![active];
        let writing = edit.is_some();
        let mut add = None;
        let mut keep = None;
        if let Some((expected, action)) = edit {
            if expected != revision {return Err(Stale);}
            match action {
                PinEdit::Clear => entries.clear(),
                PinEdit::ForgetUnavailable(verified) => keep = Some(verified),
                PinEdit::Add(id) => {
                    if entries.len() >= 5 || entries.iter().any(|(k,_)| k == id) {return Err(Unsupported);}
                    add = Some(id);
                }
                PinEdit::Remove(id) => {
                    let i = entries.iter().position(|(k,_)| k == id).ok_or(Stale)?;
                    entries.remove(i);
                }
            }
        }
        for (id, hash) in &entries {
            if let Ok(folder) = lookup(id) {
                if folder.fingerprint == *hash && !rows.iter().any(|r| r.overlaps(&folder)) {
                    rows.push(folder);
                }
            }
        }
        if let Some(verified) = keep {
            // A folder that returned or disappeared since the warning must not
            // change which pins this click removes. Reload before retrying.
            if rows.len() < 2 || !rows.iter().map(|r| &r.project).eq(verified.iter()) {
                return Err(Stale);
            }
            entries.retain(|(id, _)| verified.contains(id));
        }
        let missing = entries.len() + 1 - rows.len();
        if let Some(id) = add {
            let folder = lookup(id)?;
            if missing != 0 || rows.iter().any(|r| r.overlaps(&folder)) {return Err(Unsupported);}
            entries.push((id.into(), folder.fingerprint.clone()));
            rows.push(folder);
        }
        if !lookup(owner)?.same_folder(&rows[0]) || Instant::now() >= deadline {return Err(Stale);}
        if !writing { return Ok((rows, revision, missing)); }
        let next = if entries.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&(&rows[0].fingerprint, &entries)).map_err(|_| Unsupported)?)
        };
        pin_store::update(profile, owner, task, raw.as_deref(), next.as_deref()).map_err(|_| Unknown)?;
        let saved = pin_revision(&rows[0].fingerprint, next.as_deref());
        Ok((rows, saved, missing))
    }
}

#[cfg(test)]
mod task_root_pin_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn task_root_pins_reject_duplicates_self_and_overflow() {
        let row = |id: &str| (id.to_owned(), "a".repeat(64));
        let encode = |rows: Entries| serde_json::to_string(&("b".repeat(64), rows)).unwrap();
        assert!(parse_pins(None, "home").unwrap().is_none());
        assert!(parse_pins(Some(&encode(vec![row("one")])), "home").is_ok());
        assert!(parse_pins(Some(&encode(vec![row("home")])), "home").is_err());
        assert!(parse_pins(Some(&encode(vec![row("a"),row("a")])), "home").is_err());
        assert!(parse_pins(Some(&encode((0..6).map(|n|row(&n.to_string())).collect())), "home").is_err());
    }

    #[::core::prelude::v1::test]
    fn task_root_pins_bind_the_directory_and_worktree_registration() {
        let bind = |file, branch: &str| fingerprint("project", "folder", Identity { volume: 1, file },
            &json!({"branch":branch})).unwrap();
        assert_ne!(bind(1,"main"),bind(2,"main"));
        assert_ne!(pin_revision("a",None),pin_revision("b",None));
        assert_ne!(pin_revision("a",None),pin_revision("a",Some("updated")));
        assert_ne!(bind(1,"main"),bind(1,"other"));
    }
}
