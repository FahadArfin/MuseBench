// Only compile-time tutorial data can be copied or edited. Neither a picker
// nor a saved project can supply new template names, paths or replacement text.
use std::cell::{Cell, RefCell};
use std::os::windows::fs::OpenOptionsExt;

const TITLE: &str = "Willow & Leaf · tutorial";
const REQUEST: &str = "Add a caffeine-free tea filter";
const PLAN: &str = "Demo plan: add a caffeine preference filter to the tea collection. Offer All teas and Caffeine free choices, preserve the storefront, and keep product counts clear.";
const WELCOME: &str = "Deterministic tutorial. Only this copied sample is edited. Diffs, preview, checks and checkpoints use real local files.";
const APPLIED: &str = "Demo edit applied: caffeine controls now filter the real product collection. Inspect the diff, start the preview and check the tutorial.";

// Both source files are inert. Keep the paths in snapshot revision order.
const TEMPLATE: [&str; 2] = ["index.html", "style.css"];
// A standalone copy of templates/tea-store/style.css. Keep template updates
// deliberate because the exact authored bytes identify editable tutorials.
const STYLE: &str = include_str!("tutorial_storefront.css");
const STOREFRONT: &str = r##"<!doctype html>
<html lang="en">
<head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Willow &amp; Leaf — a slower kind of everyday</title><link rel="stylesheet" href="style.css"></head>
<body>
  <div class="announcement">A little pause, delivered. Complimentary shipping on orders $45+</div>
  <header><a class="wordmark" href="#">willow <i>&amp;</i> leaf<span>SMALL BATCH TEA</span></a><nav aria-label="Main"><a href="#collection">Our teas</a><a href="#ritual">The ritual</a><a href="#collection" class="bag">Find your cup ↗</a></nav></header>
  <main>
    <section class="hero" aria-labelledby="hero-title"><div class="hero-copy"><p class="eyebrow">ROOTED IN THE EVERYDAY</p><h1 id="hero-title">Make room for<br><em>a little slow.</em></h1><p>Thoughtfully sourced leaves. Beautifully simple blends.<br>A small ritual to bring you back to yourself.</p><a href="#collection" class="button">Explore the collection <span>↗</span></a><p class="tiny">WHOLE LEAF · SMALL BATCH · NOTHING EXTRA</p></div><div class="still-life" aria-hidden="true"><div class="sun"></div><div class="leaf leaf-one"></div><div class="leaf leaf-two"></div><div class="leaf leaf-three"></div><div class="steam s1"></div><div class="steam s2"></div><div class="cup"><div class="tea"></div></div><div class="saucer"></div><span class="image-caption">GOOD THINGS TAKE A MOMENT.</span></div></section>
    <section class="values" id="ritual"><span>Grown with care</span><span>Blended by hand</span><span>Made for your everyday</span></section>
    <section class="collection" id="collection"><div class="section-head"><div><p class="eyebrow">FIND YOUR EVERYDAY FAVORITE</p><h2>A cup for every kind of day.</h2></div><span class="collection-note">From bright beginnings to quiet evenings.</span></div><div id="filters"></div><p id="product-count" class="count" aria-live="polite"></p><div id="products" class="products"></div></section>
    <section class="closing"><span>✳</span><p>No rush. No rules.<br><em>Just a really good cup of tea.</em></p><a class="button" href="#collection">Meet your next ritual ↗</a></section>
  </main><footer><span>willow &amp; leaf</span><p>A slower kind of everyday.</p><span>© 2026 · Tutorial storefront</span></footer>
</body></html>
"##;
const EMPTY: &str = r#"<div id="filters"></div><p id="product-count" class="count" aria-live="polite"></p><div id="products" class="products"></div>"#;

// Keep the bundled storefront's CSS classes. Native radio inputs provide
// tab, arrow and screen-reader support with scripting disabled.
const CONTROLS: &str = r#"<div id="filters" class="filter-row" role="radiogroup" aria-label="Caffeine preference">
<input type="radio" name="tea" id="tea-all" checked><label class="filter" for="tea-all">All teas</label>
<input type="radio" name="tea" id="tea-free"><label class="filter" for="tea-free">Caffeine free <span>☾</span></label>
</div>"#;
const FILTER_STYLE: &str = r#"<style>
#filters input {position:absolute;clip-path:inset(50%);width:1px;height:1px}
#filters input:checked + label {background:#314d3b;color:#fffdf5;border-color:#314d3b}
#filters input:focus-visible + label {outline:3px solid #bc8f42;outline-offset:5px}
#product-count .free {display:none}
#filters:has(#tea-free:checked) ~ #products .caffeinated,
#filters:has(#tea-free:checked) ~ #product-count .all {display:none}
#filters:has(#tea-free:checked) ~ #product-count .free {display:inline}
</style>"#;

fn source_row(text: &str) -> Value {
    let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
    json!({"hash":hash,"size":text.len(),"binary":false,"object":hash,"text":text})
}
pub(super) fn revision(files: &Value) -> Result<String> {
    let mut hash = Sha256::new();
    for name in TEMPLATE {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(files[name]["hash"].as_str().ok_or(Unsupported)?.as_bytes());
        hash.update([0]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn scripts() -> Value { json!({}) }

fn template_files(enabled: bool) -> Value {
    json!({
        "index.html": source_row(&OrdinarySavedNavigation::tutorial_index(enabled)),
        "style.css": source_row(&STYLE.replace("\r\n", "\n"))
    })
}

impl OrdinarySavedNavigation {
    pub fn tutorial_stylesheet() -> &'static str { STYLE }

    /// Generate a self-contained storefront and its two radio states without
    /// a runtime, package manager, network access or project-supplied code.
    pub fn tutorial_index(enabled: bool) -> String {
        let mut section = if enabled {
            format!(r#"{CONTROLS}<p id="product-count" class="count" aria-live="polite"><span class="all">4</span><span class="free">2</span> thoughtfully blended teas</p>"#)
        } else {
            r#"<div id="filters"></div><p id="product-count" class="count" aria-live="polite">4 thoughtfully blended teas</p>"#.to_owned()
        };
        section.push_str(r#"<div id="products" class="products">"#);
        for (name, kind, note, price, caffeine, color, icon, label) in [
            ("Morning light", "GREEN TEA", "Bright, grassy &amp; quietly uplifting", 18, true, "sage", "✳", "A FRESH START"),
            ("Golden hour", "HERBAL BLEND", "Chamomile, honey notes &amp; a little calm", 16, false, "gold", "✺", "YOUR EVENING EXHALE"),
            ("A little grounding", "BLACK TEA", "Rich, rounded &amp; beautifully familiar", 20, true, "clay", "✽", "COME BACK TO YOURSELF"),
            ("Soft landing", "HERBAL BLEND", "Peppermint, lemon balm &amp; easy evenings", 17, false, "rose", "❋", "LET THE DAY GO"),
        ] {
            let (class, description) = if caffeine {
                ("product caffeinated", "Naturally caffeinated")
            } else {
                ("product", "Naturally caffeine free")
            };
            section.push_str(&format!(r#"<article class="{class}"><div class="product-art {color}"><div class="pouch">
    <span class="pouch-brand">WILLOW &amp; LEAF</span><span class="pouch-icon">{icon}</span><strong>{name}</strong>
    <span class="pouch-kind">{kind}</span><span class="pouch-bottom">WHOLE LEAF · 50g</span></div>
    <span class="art-label">{label}</span></div><div class="product-title"><h3>{name}</h3><span>${price}</span></div>
    <p>{note}</p><span class="caffeine">{description}</span></article>"#));
        }
        section.push_str("</div>");

        let markup = STOREFRONT.replacen(EMPTY, &section, 1);
        if enabled {
            markup.replacen("</head>", &format!("{FILTER_STYLE}</head>"), 1)
        } else {
            markup
        }
    }

    pub fn tutorial_filter_enabled(files: &Value) -> Option<bool> {
        if files.as_object()?.len() != TEMPLATE.len() { return None; }
        [false, true].into_iter().find(|&enabled| {
            let expected = template_files(enabled);
            TEMPLATE.iter().all(|&name| ["text", "size", "hash", "binary", "object"]
                .iter().all(|&field| files[name][field] == expected[name][field]))
        })
    }

    /// Inspect the actual authored rows, radio controls and visibility rules.
    /// This is a source check. Interactive and narrow-width review belongs in preview.
    pub fn tutorial_checks(files: &Value) -> Result<(bool, String)> {
        let enabled = Self::tutorial_filter_enabled(files).ok_or(Unsupported)?;
        let html = files["index.html"]["text"].as_str().ok_or(Unsupported)?;
        let mut all = Vec::new();
        let mut herbal = Vec::new();
        for item in html.split("<article ").skip(1) {
            let (article, _) = item.split_once("</article>").ok_or(Unsupported)?;
            let (_, title) = article.split_once("<h3>").ok_or(Unsupported)?;
            let (name, _) = title.split_once("</h3>").ok_or(Unsupported)?;
            all.push(name);
            if article.starts_with(r#"class="product">"#) {
                if !article.contains("Naturally caffeine free") || !article.contains("HERBAL BLEND") {
                    return Ok((false, format!("{name} is missing its herbal tea label.")));
                }
                herbal.push(name);
            } else if !article.starts_with(r#"class="product caffeinated">"#)
                || !article.contains("Naturally caffeinated")
            {
                return Ok((false, format!("{name} is missing its caffeine label.")));
            }
        }
        if all != ["Morning light", "Golden hour", "A little grounding", "Soft landing"]
            || herbal != ["Golden hour", "Soft landing"]
        {
            return Ok((false, format!("Found {} products and {} herbal blends. Expected four and two.", all.len(), herbal.len())));
        }
        if !enabled {
            return Ok((false, "Found four teas and two herbal blends. Apply the tutorial edit to add the caffeine filter.".into()));
        }
        if !html.contains(CONTROLS)
            || !html.contains("#filters:has(#tea-free:checked) ~ #products .caffeinated,")
            || !html.contains("#filters:has(#tea-free:checked) ~ #product-count .all {display:none}")
            || !html.contains("#filters:has(#tea-free:checked) ~ #product-count .free {display:inline}")
            || !html.contains(r#"<span class="all">4</span><span class="free">2</span>"#)
        {
            return Ok((false, "The filter controls, visibility rules or displayed counts are missing.".into()));
        }
        Ok((true, "Checked the saved HTML and CSS. All teas includes four products. Caffeine free keeps the two herbal blends, Golden hour and Soft landing. Try both choices in preview.".into()))
    }
}

pub(super) fn idle(roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline || roots.profile.schedule_runtime_in_use.load(Ordering::Acquire) {
        return Err(Unsupported);
    }
    no_pending_session_open(roots)?;
    roots.revalidate()?;
    Ok(())
}
pub(super) fn inventory(folder: &DirectoryLease) -> Result<()> {
    folder.revalidate()?;
    let mut remaining: BTreeSet<_> = TEMPLATE.into_iter().collect();
    for entry in std::fs::read_dir(&folder.facts.guid_path).map_err(|_| Stale)? {
        let entry = entry.map_err(|_| Stale)?;
        let name = entry.file_name().into_string().map_err(|_| Stale)?;
        if !remaining.remove(name.as_str()) || !entry.file_type().map_err(|_| Stale)?.is_file() {
            return Err(Unsupported);
        }
    }
    if remaining.is_empty() { Ok(()) } else { Err(Stale) }
}

fn exact(file: &File, bytes: &[u8]) -> Result<()> {
    check_regular(file, file_identity(file)?)?;
    if file.metadata().map_err(|_| Stale)?.len() != bytes.len() as u64 { return Err(Stale); }
    let mut copy = vec![0; bytes.len()];
    let mut offset = 0;
    while offset < copy.len() {
        let n = file.seek_read(&mut copy[offset..], offset as u64).map_err(|_| Stale)?;
        if n == 0 { return Err(Stale); }
        offset += n;
    }
    if copy != bytes { return Err(Stale); }
    Ok(())
}
fn write_exact(file: &File, bytes: &[u8]) -> Result<()> {
    let mut offset = 0;
    while offset < bytes.len() {
        let n = file.seek_write(&bytes[offset..], offset as u64).map_err(|_| Unsupported)?;
        if n == 0 { return Err(Unsupported); }
        offset += n;
    }
    file.set_len(bytes.len() as u64).map_err(|_| Unsupported)?;
    file.sync_all().map_err(|_| Unsupported)?;
    exact(file, bytes)
}

// Keep every original or newly created file pinned against writes, renames
// and deletion. Cleanup can only remove files created by these exact handles.
#[derive(Default)]
struct Pins {
    files: Vec<(File, bool)>,
    created: Option<DirectoryLease>,
    published: bool,
}
impl Drop for Pins {
    fn drop(&mut self) {
        if !self.published {
            for (file, fresh) in self.files.drain(..) {
                if fresh { let _ = mark_delete_on_close(&file); }
            }
            if let Some(folder) = &self.created {
                let _ = mark_delete_on_close(&folder.file);
            }
        }
    }
}
impl Pins {
    fn create(&mut self, parent: &File, leaf: &str, text: &str) -> Result<()> {
        let file = nt_open_shared_inner(Some(parent), leaf, true, true, Some(1), true)?;
        self.files.push((file, true));
        let file = &self.files.last().ok_or(Stale)?.0;
        check_regular(file, file_identity(file)?)?;
        write_exact(file, text.as_bytes())
    }
    fn hold(&mut self, parent: &File, name: &str, text: &str, create: bool) -> Result<()> {
        match nt_open_shared(Some(parent), name, false, true, Some(1)) {
            Ok(file) => {
                exact(&file, text.as_bytes())?;
                self.files.push((file, false));
                Ok(())
            }
            Err(ProfileError::MissingEntry) if create => self.create(parent, name, text),
            Err(error) => Err(error.into()),
        }
    }
    fn objects(&mut self, roots: &OrdinarySourceRoots, files: &Value, create: bool) -> Result<()> {
        let parent = roots.controller_directory();
        let store = match open_relative(parent, "source-objects", false, false) {
            Err(ProfileError::MissingEntry) if create => open_relative(parent, "source-objects", true, false)?,
            other => other?,
        };
        check_directory(&store)?;
        for name in TEMPLATE {
            let text = files[name]["text"].as_str().ok_or(Unsupported)?;
            let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
            self.hold(&store, &hash, text, create)?;
        }
        self.files.push((store, false));
        Ok(())
    }
}

fn message(db: &Connection, task: &mut Value, role: &str, text: &str, at: &str) -> Result<()> {
    let row = json!({"id":journal::uuid(db)?,"role":role,"text":text,"at":at});
    exec_turn::append_relation_message(db, task, row)
}
fn save_app(db: &Connection, mut state: Value, previous: &str, task: Value) -> Result<String> {
    state["task"] = task;
    state["drafts"] = original_drafts(db)?;
    state["error"] = Value::Null;
    let rows = state["tasks"].as_array_mut().ok_or(Unsupported)?;
    rows.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    let next = state.to_string();
    if next.len() > MEMBERS_LIMIT as usize { return Err(Unsupported); }
    if db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2", params![next, previous])? != 1 {
        return Err(Stale);
    }
    Ok(next)
}
fn confirm(
    roots: &OrdinarySourceRoots, file: Identity, epoch: u64, saved: &str,
    files: &Value, deadline: Instant,
) -> Result<()> {
    let state = json_value(saved)?;
    let project = state["activeProject"]["id"].as_str().ok_or(Unknown)?;
    let task = state["task"]["id"].as_str().ok_or(Unknown)?;
    let (actual, _, current, target) = read_closed_db(roots, deadline, |db| {
        target_for_checkout(db, Some(project), Some(task), project, &Operation::Select(Some(task), None), true)
    })?;
    if actual != file || current != epoch || target.app != saved { return Err(Unknown); }
    let path = target.project["root"].as_str().ok_or(Unknown)?;
    let capture = source::SourceCapture::open(roots, path, deadline)?;
    if &capture.files_json != files || state["task"]["revision"] != capture.revision
        || capture.scripts != scripts()
    {
        return Err(Unknown);
    }
    capture.verify(roots, deadline)
}

impl OrdinarySavedNavigation {
    pub fn create_demo(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        deadline: Instant,
    ) -> Result<String> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let inspect = |db: &Connection| -> Result<String> {
            idle(&roots, deadline)?;
            let (raw, state) = navigation_owner(db, prior_project, prior_task, true, &[])?;
            if !ledger_idle(db)?
                || state["projects"].as_array().is_none_or(|p| p.len() >= 100)
                || state["tasks"].as_array().is_none_or(|t| t.len() >= 1000)
            {
                return Err(Unsupported);
            }
            Ok(raw)
        };
        let (file, stamp, epoch, raw) = read_closed_db(&roots, deadline, inspect)?;
        let mut state = json_value(&raw)?;
        let previous = state["activeProject"]["root"].as_str()
            .map(|path| roots.hold_project_workspace(path)).transpose()?;
        let files = template_files(false);
        if Self::tutorial_filter_enabled(&files) != Some(false) { return Err(Unsupported); }
        let base = revision(&files)?;
        let staged = RefCell::new(Pins::default());
        let result = commit_closed(&roots, file, &stamp, epoch, deadline, |db| {
            if inspect(db)? != raw { return Err(Stale); }
            let project = journal::uuid(db)?;
            let folder = format!("tea-store-{}", &journal::uuid(db)?[..8]);
            let parent = &roots.handles.directories[2];
            let directory = nt_open_shared_inner(Some(&parent.file), &folder, true, false, Some(1), true)?;
            let mut pins = staged.borrow_mut();
            pins.created = Some(DirectoryLease::from_file(directory)?);
            let directory = pins.created.as_ref().ok_or(Stale)?;
            check_parent(&parent.facts, &directory.facts)?;
            let dir = directory.file.try_clone().map_err(|_| Stale)?;
            let path = normalized_path(&dir, 0)?;
            let path = path.strip_prefix(r"\\?\").ok_or(Unsupported)?;
            for name in TEMPLATE {
                pins.create(&dir, name, files[name]["text"].as_str().ok_or(Unsupported)?)?;
            }
            pins.objects(&roots, &files, true)?;

            let entry = json!({"id":project,"root":path,"name":TITLE,"demo":true,"scripts":scripts(),
                "repositoryUrl":null,"branch":null});
            db.execute("INSERT INTO projects(id,json) VALUES(?,?)", params![project,entry.to_string()])?;
            state["projects"].as_array_mut().ok_or(Unsupported)?.push(entry.clone());
            state["activeProject"] = entry;
            let at: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
            // The common shell records baseline and coverage. Its manual
            // opening messages are intentionally replaced by the tutorial.
            let mut task = create_task_shell(
                db, &project, REQUEST, ChatMode::Manual, None, &files, &base, &at, false,
            )?;
            task["mode"] = json!("demo");
            task["plan"] = json!(PLAN);
            task["criteria"] = json!([
                "Caffeine free shows only herbal teas.",
                "All teas restores the full collection.",
                "The storefront works at narrow widths."
            ]);
            message(db, &mut task, "system", WELCOME, &at)?;
            message(db, &mut task, "assistant", PLAN, &at)?;
            let task_id = task["id"].as_str().ok_or(Unsupported)?;
            db.execute("INSERT INTO tasks(id,json) VALUES(?,?)", params![task_id, task.to_string()])?;
            state["tasks"].as_array_mut().ok_or(Unsupported)?.insert(0, json!({
                "id":task_id,"projectId":project,"title":REQUEST,"mode":"demo","chatRelation":null,
                "createdAt":at,"updatedAt":at,"acceptedRevision":null,"runtimeBusy":false,
                "runtimeStatus":null,"runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null
            }));
            Ok((project, save_app(db, state, &raw, task)?))
        }, || {
            idle(&roots, deadline)?;
            if let Some(owner) = &previous { roots.check_project_workspace(owner)?; }
            let pins = staged.borrow();
            let dir = pins.created.as_ref().ok_or(Stale)?;
            check_parent(&roots.handles.directories[2].facts, &dir.facts)?;
            inventory(dir)
        });
        // An uncertain SQL commit must retain the entire staged sample.
        if result.is_ok() || matches!(result, Err(Unknown)) { staged.borrow_mut().published = true; }
        let ((project, after), next) = result?;
        drop(staged);
        confirm(&roots, file, next, &after, &files, deadline).map_err(|_| Unknown)?;
        Ok(project)
    }
}

fn reviewed(db: &Connection, project: &str, task: &str) -> Result<Target> {
    let selection = target_for_checkout(
        db, Some(project), Some(task), project, &Operation::Select(Some(task), None), true,
    )?;
    let record = selection.task.as_ref().ok_or(Unsupported)?;
    if selection.project["demo"] != true || !selection.project["worktree"].is_null()
        || selection.project["scripts"] != scripts() || record["mode"] != "demo"
        || record["planApproved"] != true || !record["runtimeComplete"].is_boolean()
        || !record["nativeSession"].is_null() || !record["reviewContract"].is_null()
        || record["goal"]["driver"]["armed"] == true
        || !record["promptQueue"].as_array().is_some_and(Vec::is_empty)
        || !ledger_idle(db)?
    {
        return Err(Unsupported);
    }
    let state = json_value(&selection.app)?;
    let mut summaries = state["tasks"].as_array().ok_or(Stale)?.iter().filter(|t| t["id"] == task);
    let row = summaries.next().ok_or(Stale)?;
    if summaries.next().is_some() || row["mode"] != "demo" || row["projectId"] != project
        || row["updatedAt"] != record["updatedAt"] || row["archived"] == true
        || state["activeProject"] != selection.project || state["task"] != *record
    {
        return Err(Stale);
    }
    let raw: String = db.query_row("SELECT json FROM tasks WHERE id=?1", [task], |r| r.get(0))?;
    if !journal::eligible(db, &selection.app, &raw, project, task)? { return Err(Unsupported); }
    Ok(selection)
}

impl OrdinarySavedNavigation {
    pub fn apply_demo(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<String> {
        if !valid_id(project) || !valid_id(task) { return Err(Unsupported); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        idle(&roots, deadline)?;
        let (file, stamp, epoch, selected) = read_closed_db(&roots, deadline, |db| reviewed(db, project, task))?;
        let base = selected.baseline.as_ref().ok_or(Unsupported)?;
        let base_revision = selected.baseline_revision.as_deref().ok_or(Unsupported)?;
        if Self::tutorial_filter_enabled(base) != Some(false) || revision(base)? != base_revision {
            return Err(Unsupported);
        }
        let path = selected.project["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(path)?;
        let [folder] = workspace.held.as_slice() else { return Err(Unsupported) };
        let suffix = folder.facts.guid_path.rsplit('\\').next()
            .and_then(|name| name.strip_prefix("tea-store-")).ok_or(Unsupported)?;
        if suffix.len() != 8 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Unsupported);
        }
        inventory(folder)?;
        let mut pins = Pins::default();
        pins.objects(&roots, base, false)?;
        let record = selected.task.as_ref().ok_or(Stale)?;
        let edited = template_files(true);
        let after_revision = revision(&edited)?;
        if record["runtimeComplete"] == true {
            // Rechecking the same finished sample is read-only. Revalidate
            // both snapshots and the selected owner before acknowledging it.
            let source = source::SourceCapture::open(&roots, path, deadline)?;
            if record["revision"] != after_revision || source.revision != after_revision
                || source.files_json != edited || source.scripts != scripts()
            {
                return Err(Stale);
            }
            let (owner, latest_stamp, current, again) = read_closed_db(
                &roots, deadline, |db| reviewed(db, project, task),
            )?;
            if file != owner || stamp != latest_stamp || epoch != current || selected != again {
                return Err(Stale);
            }
            idle(&roots, deadline)?;
            inventory(folder)?;
            source.verify(&roots, deadline)?;
            return Ok(after_revision);
        }
        if record["revision"] != base_revision { return Err(Stale); }
        for name in TEMPLATE {
            if name != "index.html" {
                pins.hold(&folder.file, name, base[name]["text"].as_str().ok_or(Unsupported)?, false)?;
            }
        }
        let old = base["index.html"]["text"].as_str().ok_or(Unsupported)?;
        let replacement = edited["index.html"]["text"].as_str().ok_or(Unsupported)?;
        let changes = snapshot_changes(base, base_revision, &edited, &after_revision, deadline)?;

        // Pin the native child before asking for write access. Open only the
        // existing file, deny concurrent writes/deletion, and check its exact
        // identity and preimage before any byte is touched.
        let index = nt_open_shared(Some(&folder.file), "index.html", false, true, Some(3))?;
        let id = file_identity(&index)?;
        check_regular(&index, id)?;
        let writer = std::fs::OpenOptions::new().read(true).write(true)
            .share_mode(1).custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
            .open(normalized_path(&index, 1)?).map_err(|_| Stale)?;
        check_regular(&writer, id)?;
        exact(&writer, old.as_bytes())?;

        let dispatched = Cell::new(false);
        let result = commit_closed(&roots, file, &stamp, epoch, deadline, |db| {
            if reviewed(db, project, task)? != selected { return Err(Stale); }
            pins.objects(&roots, &edited, true)?;
            let mut state = json_value(&selected.app)?;
            let mut record = selected.task.clone().ok_or(Stale)?;
            let at: String = db.query_row(
                "SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'))",
                [record["updatedAt"].as_str().ok_or(Stale)?], |r| r.get(0),
            )?;
            record["updatedAt"] = json!(at);
            record["runtimeComplete"] = json!(true);
            record["revision"] = json!(after_revision);
            record["changes"] = changes;
            record["previewRevision"] = Value::Null;
            record["acceptedRevision"] = Value::Null;
            if let Some(check) = record["check"].as_object_mut() {
                check.insert("status".into(), json!("stale"));
            }
            message(db, &mut record, "assistant", APPLIED, &at)?;
            if db.execute("UPDATE tasks SET json=? WHERE id=?", params![record.to_string(), task])? != 1 {
                return Err(Stale);
            }
            let row = state["tasks"].as_array_mut().and_then(|rows| rows.iter_mut().find(|r| r["id"] == task)).ok_or(Stale)?;
            row["updatedAt"] = json!(at);
            row["acceptedRevision"] = Value::Null;
            row["runtimeComplete"] = json!(true);
            save_app(db, state, &selected.app, record)
        }, || {
            idle(&roots, deadline)?;
            roots.check_project_workspace(&workspace)?;
            inventory(folder)?;
            check_regular(&writer, id)?;
            exact(&writer, old.as_bytes())?;
            dispatched.set(true);
            write_exact(&writer, replacement.as_bytes())?;
            inventory(folder)
        });
        // The source and SQLite are separate durable resources. Preserve the
        // corresponding object and fence the UI on any post-write uncertainty.
        pins.published = result.is_ok() || dispatched.get();
        let (saved, next) = result.map_err(|e| if dispatched.get() { Unknown } else { e })?;
        drop(writer);
        drop(index);
        drop(pins);
        confirm(&roots, file, next, &saved, &edited, deadline).map_err(|_| Unknown)?;
        Ok(after_revision)
    }
}
