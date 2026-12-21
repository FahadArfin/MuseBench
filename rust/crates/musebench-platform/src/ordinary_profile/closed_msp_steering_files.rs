pub(super) fn hold_selected(
    roots: &OrdinarySourceRoots,
    root: &str,
    refs: &[Value],
    deadline: Instant,
) -> Result<(Value, String, super::super::SourceFence)> {
    if refs.len() > 8 {
        return Err(Unsupported);
    }
    // Obtain the same canonical eligible inventory as the source browser, then
    // release unrelated project files immediately. Only selected bytes and
    // their original content-addressed objects need to survive the pipe write.
    let snapshot = SourceCapture::open(roots, root, deadline)?;
    let mut selected = json!({});
    for r in refs {
        let path = r["path"].as_str().ok_or(Unsupported)?;
        let file = snapshot.files_json.get(path).ok_or(Stale)?;
        if file["hash"] != r["hash"] || file["binary"] != false || !file["text"].is_string() {
            return Err(Stale);
        }
        selected[path] = file.clone();
    }
    let revision = snapshot.revision.clone();
    drop(snapshot);
    let workspace = roots.hold_project_workspace(root)?;
    let root_dir = held_root(roots, &workspace)?;
    let objects = open_relative(
        &roots.handles.directories[0].file,
        "source-objects",
        false,
        false,
    )?;
    check_directory(&objects)?;
    let mut held = vec![objects.try_clone().map_err(|_| Stale)?];
    for r in refs {
        let path = r["path"].as_str().ok_or(Unsupported)?;
        let hash = r["hash"].as_str().ok_or(Unsupported)?;
        let mut parts = path.split('/').peekable();
        let mut parent = root_dir.try_clone().map_err(|_| Stale)?;
        while let Some(part) = parts.next() {
            if Instant::now() >= deadline
                || part.is_empty()
                || matches!(part, "." | "..")
                || part.contains(['\\', ':', '\0'])
                || excluded(part)
            {
                return Err(Unsupported);
            }
            if parts.peek().is_some() {
                let next = open_relative(&parent, part, false, false)?;
                check_directory(&next)?;
                if Path::new(&normalized_path(&next, 0)?)
                    .file_name()
                    .and_then(|n| n.to_str())
                    != Some(part)
                {
                    return Err(Stale);
                }
                held.push(parent);
                parent = next;
            } else {
                let (file, data) = contents(&parent, part, 96000)?;
                if Path::new(&normalized_path(&file, 0)?)
                    .file_name()
                    .and_then(|n| n.to_str())
                    != Some(part)
                {
                    return Err(Stale);
                }
                let (object, original) = contents(&objects, hash, data.len())?;
                if data != original
                    || format!("{:x}", Sha256::digest(&data)) != hash
                    || selected[path]["text"].as_str().map(str::as_bytes) != Some(data.as_slice())
                {
                    return Err(Stale);
                }
                held.extend([file, object]);
                break;
            }
        }
        held.push(parent);
    }
    let roots = roots.clone();
    Ok((
        selected,
        revision,
        Arc::new(move |until| {
            if Instant::now() >= until || held.is_empty() {
                return Err(Stale);
            }
            roots.check_project_workspace(&workspace).map_err(|_| Stale)
        }),
    ))
}
