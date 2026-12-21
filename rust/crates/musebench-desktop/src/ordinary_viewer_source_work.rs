enum SourceWork {
    Search(ProjectSourceMode, bool, String),
    Linked(String, String, Option<ProjectSourceHit>, Option<SourceOperation>),
    Open(usize, ProjectSourceHit),
}

enum SourceResult {
    Matches(ProjectSourcePage, Duration),
    Preview {
        index: usize,
        owner: Owner,
        document: Arc<Snapshot>,
        range: std::ops::Range<usize>,
    },
}

const SOURCE_CHANGED: &str =
    "This match could not be verified. Search again to review the current files.";

// Project references use one-based UTF-16 columns. The selectable native
// reader uses byte ranges in the BOM-stripped document. Reject a position
// inside a surrogate pair or outside the original source line.
fn source_range(document: &Snapshot, hit: &ProjectSourceHit) -> Option<std::ops::Range<usize>> {
    let Content::Text(text) = &document.content else { return None };
    if text.too_large || hit.length == 0 || document.sha != hit.hash { return None; }
    let source: &str = text.source.as_ref();
    let start = match hit.line {
        0 => return None,
        1 => 0,
        n => source.match_indices('\n').nth(n - 2)?.0 + 1,
    };
    let line = source[start..].split('\n').next()?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    fn to_byte(s: &str, mut units: usize) -> Option<usize> {
        for (byte, ch) in s.char_indices() {
            if units == 0 { return Some(byte); }
            units = units.checked_sub(ch.len_utf16())?;
        }
        (units == 0).then_some(s.len())
    }
    let column = to_byte(line, hit.column.checked_sub(1)?)?;
    let length = to_byte(&line[column..], hit.length)?;
    Some(start + column..start + column + length)
}

fn reviewed_source_hit(owner: &OrdinaryProjectDocuments, hit: &ProjectSourceHit,
    cancel: &AtomicBool, budget: &Deadline) -> Result<(OrdinaryProjectDocuments, Snapshot), &'static str>
{
    budget.check()?;
    if cancel.load(Ordering::Acquire) { return Err("Opening stopped."); }
    let (folder, file) = owner.open_source_hit(hit, budget.until).map_err(|_| {
        if owner.verify(budget.until).is_err() { STALE } else { SOURCE_CHANGED }
    })?;
    budget.check()?;
    if cancel.load(Ordering::Acquire) { return Err("Opening stopped."); }
    let document = Snapshot::from_held(file, budget)?;
    if document.sha != hit.hash { return Err(SOURCE_CHANGED); }
    folder.verify(budget.until).map_err(|_| SOURCE_CHANGED)?;
    owner.verify(budget.until).map_err(|_| STALE)?;
    Ok((folder, document))
}

fn position_name(document: &Snapshot, hit: &ProjectSourceHit, query: &str) -> Result<String, &'static str> {
    let range = source_range(document, hit).ok_or(SOURCE_CHANGED)?;
    let Content::Text(text) = &document.content else { return Err(SOURCE_CHANGED) };
    let source: &str = text.source.as_ref();
    if source.get(range.clone()) != Some(query) { return Err(SOURCE_CHANGED); }
    let before = source[..range.start].trim_end();
    if !before.ends_with('.') || before.ends_with("...") { return Ok(query.to_owned()); }
    // Selecting the member of Tools.format must not silently resolve to
    // an unrelated local function called format.
    let prefix = before.strip_suffix("?.").or_else(|| before.strip_suffix('.')).unwrap_or("").trim_end();
    let object = prefix.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next().unwrap_or("");
    if !source_identifier(object) || prefix[..prefix.len() - object.len()].trim_end().ends_with('.') {
        return Err("Choose a local name or a directly imported namespace member.");
    }
    Ok(format!("{object}.{query}"))
}

// A pasted reference only narrows the same reviewed source search. Never
// pass a path from an input field to a file-opening operation.
fn source_filter_position(value: &str) -> Option<(&str, usize, usize)> {
    let (rest, column) = value.trim().rsplit_once(':')?;
    let (path, line) = rest.rsplit_once(':')?;
    if path.is_empty() || path.contains(':') { return None; }
    let line = line.parse::<usize>().ok()?;
    let column = column.parse::<usize>().ok()?;
    (line > 0 && column > 0).then_some((path, line, column))
}

// Recognize only a direct base or interface in a nearby class header.
// Nested type arguments and type parameter constraints are not implementations.
fn class_clause(prefix: &str) -> Option<(&'static str, Option<&str>)> {
    let mut start = prefix.len().saturating_sub(4096);
    while !prefix.is_char_boundary(start) { start += 1; }
    let mut text = prefix[start..].rsplit([';', '{', '}']).next()?;
    let mut tokens = Vec::new();
    let mut generic = 0usize;
    while !text.is_empty() {
        text = text.trim_start();
        if text.is_empty() { break; }
        if let Some(comment) = text.strip_prefix("//") {
            text = comment.split_once(['\r', '\n'])?.1;
            continue;
        }
        if let Some(comment) = text.strip_prefix("/*") {
            text = comment.split_once("*/")?.1;
            continue;
        }
        let first = text.chars().next()?;
        let end = text.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(text.len()).max(first.len_utf8());
        let token = &text[..end];
        text = &text[end..];
        match token {
            "<" => generic += 1,
            ">" => generic = generic.saturating_sub(1),
            _ if generic == 0 => tokens.push(token),
            _ => {}
        }
    }
    if generic != 0 { return None; }
    let index = tokens.iter().rposition(|&t| t == "class")?;
    let mut header = &tokens[index + 1..];
    let class = header.first().copied()
        .filter(|&t| source_identifier(t) && !matches!(t, "extends" | "implements"));
    if class.is_some() {
        header = &header[1..];
    }
    let mut clause = None;
    let mut expects_name = false;
    for &token in header {
        match token {
            "extends" if clause.is_none() => {
                clause = Some("Possible subclass");
                expects_name = true;
            }
            "implements" if !expects_name => {
                clause = Some("Possible implementation");
                expects_name = true;
            }
            "," if !expects_name && clause == Some("Possible implementation") => expects_name = true,
            "." if !expects_name && clause.is_some() => expects_name = true,
            _ if expects_name && source_identifier(token) => expects_name = false,
            _ => return None,
        }
    }
    if expects_name { Some((clause?, class)) } else { None }
}

fn implementation_hits(owner: &OrdinaryProjectDocuments, page: &mut ProjectSourcePage,
    cancel: &AtomicBool, budget: &Deadline) -> Result<(), &'static str>
{
    let mut previous: Option<(String, Snapshot)> = None;
    for mut hit in std::mem::take(&mut page.hits) {
        let Some((role, spelling)) = &hit.linked else { continue };
        let indirect = *role == "Possible indirect implementation";
        if !indirect && !matches!(*role, "Possible reference" | "Possible namespace reference") { continue; }
        if cancel.load(Ordering::Acquire) { return Err("Search stopped."); }
        if Instant::now() >= budget.until { page.truncated = true; break; }
        if !previous.as_ref().is_some_and(|(path, doc)| path == &hit.path && doc.sha == hit.hash) {
            let (_, document) = reviewed_source_hit(owner, &hit, cancel, budget)?;
            previous = Some((hit.path.clone(), document));
        }
        let (_, doc) = previous.as_ref().ok_or(SOURCE_CHANGED)?;
        let range = source_range(doc, &hit).ok_or(SOURCE_CHANGED)?;
        let Content::Text(text) = &doc.content else { return Err(SOURCE_CHANGED) };
        let source: &str = text.source.as_ref();
        if source.get(range.clone()) != Some(spelling.as_str()) { return Err(SOURCE_CHANGED); }
        if indirect {
            page.hits.push(hit);
        } else if let Some((clause, class)) = class_clause(&source[..range.start]) {
            if let Some(class) = class.filter(|name| name.len() <= 160) {
                let title = format!("class {class}");
                if !hit.preview.contains(&title) { hit.preview = format!("{title} · {}", hit.preview); }
            }
            hit.linked = Some((clause, spelling.clone()));
            page.hits.push(hit);
        }
    }
    Ok(())
}

fn source_lock<'a, T>(owner: &'a Mutex<T>, cancel: &AtomicBool,
    budget: &Deadline) -> Result<std::sync::MutexGuard<'a, T>, &'static str>
{
    loop {
        budget.check()?;
        if cancel.load(Ordering::Acquire) { return Err("Search stopped."); }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(STALE),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

#[cfg(test)]
mod source_lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn source_lock_honors_cancel_and_expired_deadline() {
        let owner = Mutex::new(());
        let live = Arc::new(AtomicBool::new(true));
        let mut budget = Deadline::new(live);
        let cancel = AtomicBool::new(false);
        assert!(source_lock(&owner, &cancel, &budget).is_ok());
        let _held = owner.lock().unwrap();
        cancel.store(true, Ordering::Release);
        assert!(matches!(source_lock(&owner, &cancel, &budget), Err("Search stopped.")));
        cancel.store(false, Ordering::Release);
        budget.until = Instant::now();
        assert!(source_lock(&owner, &cancel, &budget).is_err());
    }
}

fn run_source_work(work: SourceWork, original: &Owner, query: &str, cancel: &AtomicBool,
    budget: &Deadline) -> Result<SourceResult, &'static str>
{
    budget.check()?;
    let owner = source_lock(original, cancel, budget)?;
    budget.check()?;
    if cancel.load(Ordering::Acquire) { return Err("Search stopped."); }
    let result = match work {
        SourceWork::Linked(path, hash, position, operation) => {
            let start = Instant::now();
            let name = if let Some(hit) = position {
                if hit.path != path || hit.hash != hash { return Err(SOURCE_CHANGED); }
                let (_, document) = reviewed_source_hit(&owner, &hit, cancel, budget)?;
                position_name(&document, &hit, query)?
            } else { query.to_owned() };
            let mut page = if operation == Some(SourceOperation::Hover) {
                owner.linked_source_info(&name, &path, &hash, cancel, budget.until)
            } else if operation == Some(SourceOperation::Implementation) {
                owner.linked_implementations(&name, &path, &hash, cancel, budget.until)
            } else {
                owner.linked_sources(&name, &path, &hash, cancel, budget.until)
            }
                .map_err(|err| match err {
                    ColdComposerError::Stale => STALE,
                    _ => "The source file or identifier could not be verified. Reopen the file and select a name.",
                })?;
            if !page.hits.is_empty() {
                match operation {
                    Some(SourceOperation::Hover) => {
                        let [hit] = page.hits.as_slice() else { return Err(SOURCE_CHANGED) };
                        let Some(("Declaration", symbol)) = &hit.linked else { return Err(SOURCE_CHANGED) };
                        let (_, document) = reviewed_source_hit(&owner, hit, cancel, budget)?;
                        let range = source_range(&document, hit).ok_or(SOURCE_CHANGED)?;
                        let Content::Text(text) = &document.content else { return Err(SOURCE_CHANGED) };
                        let source: &str = text.source.as_ref();
                        if source.get(range) != Some(symbol.as_str()) || page.quick_info.is_none() {
                            return Err(SOURCE_CHANGED);
                        }
                    }
                    Some(SourceOperation::Definition) => page.hits.retain(|hit| hit.definition),
                    Some(SourceOperation::References) => {
                        page.hits.retain(|hit| !hit.definition);
                        if page.hits.is_empty() { page.link_note = Some("No linked references in the scanned files"); }
                    }
                    Some(SourceOperation::Implementation) => {
                        implementation_hits(&owner, &mut page, cancel, budget)?;
                        if page.hits.is_empty() { page.link_note = Some("No linked implements or extends clauses found in the scanned references"); }
                    }
                    None => {}
                }
            }
            SourceResult::Matches(page, start.elapsed())
        }
        SourceWork::Search(mode, case_sensitive, filter) => {
            let start = Instant::now();
            let position = if mode.script() { source_filter_position(&filter) } else { None };
            let path = position.map_or(filter.as_str(), |(path, _, _)| path);
            let mut page = owner.search_sources_in(query, mode, case_sensitive, path, cancel, budget.until)
                .map_err(|err| match err {
                    ColdComposerError::Stale => STALE,
                    _ => "Project search is unavailable. Try again or narrow the search.",
                })?;
            if let Some((path, line, column)) = position {
                let path = path.replace('\\', "/");
                page.hits.retain(|hit| hit.path == path && hit.line == line
                    && hit.column <= column
                    && hit.column.checked_add(hit.length).is_some_and(|end| column < end));
                if page.hits.is_empty() {
                    page.link_note = Some("No matching name at that position. Check the path, line and UTF-16 column");
                }
            }
            SourceResult::Matches(page, start.elapsed())
        }
        SourceWork::Open(index, hit) => {
            let (folder, document) = reviewed_source_hit(&owner, &hit, cancel, budget)?;
            let range = source_range(&document, &hit).ok_or(SOURCE_CHANGED)?;
            SourceResult::Preview { index, owner: Arc::new(Mutex::new(folder)), document: Arc::new(document), range }
        }
    };
    budget.check()?;
    Ok(result)
}

fn start_source_work(serial: u64, generation: u64, original: Owner, query: String,
    operation: SourceWork, cancel: Arc<AtomicBool>, budget: Deadline,
    w: &mut Window, cx: &mut Context<OrdinaryStartupView>)
{
    let job = cx.background_executor().spawn(async move {
        let result = run_source_work(operation, &original, &query, &cancel, &budget);
        (result, original, query, cancel)
    });
    cx.spawn_in(w, async move |this, cx| {
        let (result, original, query, cancel) = job.await;
        let _ = this.update_in(cx, |this, w, cx| {
            let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial
                && v.live.load(Ordering::Acquire)) else { return };
            let Some(b) = v.project.as_mut() else { return };
            let Some(s) = b.search.as_mut().filter(|s| s.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &cancel)))
                else { return };
            s.job = None;
            v.pending = false;
            let held = if s.preview.is_some() { &b.suspended } else { &b.owner };
            if this.closing || this.section != Section::Code || this.selected != this.saved.sidebar.active
                || this.selected.as_ref() != Some(&s.owner) || b.from_message
                || !held.as_ref().is_some_and(|owner| Arc::ptr_eq(&original, owner))
            {
                b.invalidate();
                v.snapshot = None;
                v.notice = STALE.into();
                cx.notify();
                return;
            }
            // Return focus only when the disappearing Cancel button still owns it.
            if s.cancel_focus.is_focused(w) && !super::super::shortcuts::native_composition() {
                s.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            if cancel.load(Ordering::Acquire) || generation != s.generation || !s.expanded
                || s.query.read(cx).value().as_ref() != query.as_str()
            {
                v.notice = "Search stopped.".into();
                cx.notify();
                return;
            }
            match result {
                Err(STALE) => {
                    b.invalidate();
                    v.snapshot = None;
                    v.notice = STALE.into();
                }
                Err(message) => v.notice = message.into(),
                Ok(SourceResult::Matches(page, elapsed)) => {
                    s.result = Some(page);
                    s.elapsed = elapsed;
                    s.cursor = 0;
                    v.notice.clear();
                }
                Ok(SourceResult::Preview { index, owner, document, range }) => {
                    let Some(hit) = s.hits().get(index) else {
                        v.notice = SOURCE_CHANGED.into();
                        cx.notify();
                        return;
                    };
                    let spelling = hit.linked.as_ref().map_or(query.as_str(), |(_, name)| name.as_str());
                    if hit.hash != document.sha || v.comments.active || !v.comments.rows.is_empty()
                        || v.comments.writing || v.comments.capturing || v.comments.speech_busy()
                        || !v.reading.reveal_project_hit(&document, range, spelling, hit.line, hit.column, w, cx)
                    {
                        v.notice = SOURCE_CHANGED.into();
                        cx.notify();
                        return;
                    }
                    if b.suspended.is_none() { b.suspended = b.owner.take(); }
                    b.owner = Some(owner);
                    s.generation = s.generation.wrapping_add(1);
                    s.cursor = index;
                    s.preview = Some(index);
                    v.comments.reset();
                    v.selection = Default::default();
                    v.snapshot = Some(document);
                    v.show_source = false;
                    v.slide_text = false;
                    v.page = 0;
                    v.focus.focus(w, cx);
                    let zoom = v.zoom;
                    this.show_document_page(0, zoom, cx);
                }
            }
            cx.notify();
        });
    }).detach();
}
