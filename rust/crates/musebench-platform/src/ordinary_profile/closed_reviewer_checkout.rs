fn review_projects(
    db: &Connection,
    app: &Value,
    parent: &Value,
    destination: &str,
) -> Result<Value> {
    let candidates = app["projects"]
        .as_array()
        .filter(|rows| rows.len() <= 100)
        .ok_or(Unsupported)?;
    let mut matches = candidates.iter().filter(|r| r["id"] == destination);
    let candidate = matches.next().ok_or(Stale)?;
    if matches.next().is_some() {
        return Err(Stale);
    }
    if candidate != parent {
        let common = parent["worktree"]["sourceRoot"]
            .as_str()
            .or(parent["root"].as_str())
            .ok_or(Unsupported)?;
        if candidate["worktree"]["sourceRoot"].as_str() != Some(common) {
            return Err(Unsupported);
        }
    }
    let raw: String = db
        .query_row(
            "SELECT json FROM projects WHERE id=? AND length(CAST(json AS BLOB))<=524288",
            [destination],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Stale)?;
    if json_value(&raw)? != *candidate {
        return Err(Stale);
    }
    Ok(candidate.clone())
}
fn hold_project_link(
    roots: &OrdinarySourceRoots,
    project: &Value,
) -> Result<Option<managed_checkout::ManagedCheckout>> {
    if project["worktree"].is_null() {
        return Ok(None);
    }
    let checked = managed_checkout::ManagedCheckout::open(
        roots,
        project["root"].as_str().ok_or(Unsupported)?,
    )?;
    if !managed_checkout::registered_project(project, checked.record()) {
        return Err(Stale);
    }
    Ok(Some(checked))
}
fn paired_snapshot<T>(
    roots: &OrdinarySourceRoots,
    parent: &Value,
    destination: &Value,
    deadline: Instant,
    publish: Option<&str>,
    apply: impl FnOnce(&Value, &str, &dyn Fn() -> Result<()>) -> Result<T>,
) -> Result<T> {
    let parent_link = hold_project_link(roots, parent)?;
    let to_link = hold_project_link(roots, destination)?;
    let original = parent["root"].as_str().ok_or(Unsupported)?;
    let selected = destination["root"].as_str().ok_or(Unsupported)?;
    let verify_links = || -> Result<()> {
        if let Some(link) = &parent_link {
            link.verify(roots)?;
        }
        if let Some(link) = &to_link {
            link.verify(roots)?;
        }
        Ok(())
    };
    if original == selected {
        if parent != destination {
            return Err(Stale);
        }
        return exec_turn::reviewer_snapshot(
            roots,
            original,
            deadline,
            publish,
            |files, rev, verify| {
                apply(files, rev, &|| {
                    verify_links()?;
                    verify()
                })
            },
        );
    }
    exec_turn::reviewer_snapshot(
        roots,
        original,
        deadline,
        None,
        |_, expected, verify_parent| {
            exec_turn::reviewer_snapshot(
                roots,
                selected,
                deadline,
                publish,
                |files, rev, verify_to| {
                    if expected != rev {
                        return Err(Stale);
                    }
                    apply(files, rev, &|| {
                        verify_links()?;
                        verify_parent()?;
                        verify_to()
                    })
                },
            )
        },
    )
}
impl SavedReviewerRequest {
    pub fn checkout_choices(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        parent: &str,
        deadline: Instant,
    ) -> Result<Vec<(String, String)>> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, choices) = read_closed_db(&roots, deadline, |db| {
            let (app, src) = parent_rows(&roots, db, project, parent)?;
            let mut choices = Vec::new();
            for p in app["projects"]
                .as_array()
                .filter(|xs| xs.len() <= 100)
                .ok_or(Unsupported)?
            {
                if Instant::now() >= deadline {
                    return Err(Unsupported);
                }
                let (Some(id), Some(name)) = (p["id"].as_str(), p["name"].as_str()) else {
                    continue;
                };
                if !valid_id(id)
                    || name.is_empty()
                    || name.encode_utf16().count() > 256
                    || name.chars().any(char::is_control)
                {
                    continue;
                }
                if review_projects(db, &app, &src, id).is_ok()
                    && hold_project_link(&roots, p).is_ok()
                {
                    choices.push((id.into(), name.into()));
                }
            }
            Ok(choices)
        })?;
        Ok(choices)
    }
}
