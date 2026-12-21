#[path = "ordinary_terminal_keys.rs"]
mod terminal_keys;

use std::sync::atomic::{AtomicBool as TerminalFlag, Ordering as TerminalOrder};

// A terminal mirrors one reviewed Job sequence. Keep only filtered snapshots in
// the window, never a queue of pipe chunks or an independent process handle.
struct CommandTerminal {
    owner: Selection,
    input: Option<musebench_platform::process::ManagedTerminalInput>,
    console: bool,
    created_task: std::sync::OnceLock<String>,
    generation: String,
    operation: &'static str,
    revision: String,
    names: Vec<String>,
    snapshots: std::sync::Mutex<Vec<String>>,
    frozen: std::sync::Mutex<Option<Arc<Vec<String>>>>,
    changed: TerminalFlag,
}

struct TerminalPasteReview {
    run: Arc<CommandTerminal>,
    field: Entity<InputState>,
    text: zeroize::Zeroizing<String>,
    selected: usize,
    identity: Arc<()>,
    focus: FocusHandle,
    _focus_out: Subscription,
    _activation: Subscription,
}

fn terminal_paste_line_valid(line:&str)->bool {
    line.len()<=1024 && !line.chars().any(|c| c.is_control() || matches!(c,'\u{2028}'|'\u{2029}'))
}

// An issued action from the editor must not run while clipboard review owns
// the input surface, even if it was queued before that review appeared.
fn terminal_copy_allowed(interactive: bool) -> bool { !interactive }
fn terminal_input_unfrozen(frozen: Option<bool>) -> bool { frozen == Some(false) }

fn terminal_input_action_allowed(owned: bool, reviewing_paste: bool, composing: bool) -> bool {
    owned && !reviewing_paste && !composing
}

impl CommandTerminal {
    fn new(owner: Selection, generation: String, review: &SavedWorktreeSetup, interactive: bool, console: bool) -> Self {
        let names = review.declaration()["scripts"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .map(|script| terminal_line(script["name"].as_str().unwrap_or("command")))
            .collect();
        Self {
            owner,
            input: interactive.then(|| if console {
                musebench_platform::process::ManagedTerminalInput::reviewed_console()
            } else { Default::default() }),
            console: interactive && console,
            created_task: Default::default(),
            generation,
            operation: review.operation(),
            revision: review.revision().to_owned(),
            names,
            snapshots: Default::default(),
            frozen: Default::default(),
            changed: TerminalFlag::new(false),
        }
    }

    fn publish(&self, index: usize, text: &str, finished: bool) {
        if index >= self.names.len() {
            return;
        }
        let next = if self.input.is_some() {
            interactive_projection(text, finished, SCROLLBACK_LINES, SCROLLBACK_BYTES)
        } else {
            terminal_projection(text, finished, SCROLLBACK_LINES, SCROLLBACK_BYTES)
        };
        if let Ok(mut rows) = self.snapshots.lock() {
            if rows.len() <= index {
                rows.resize(index + 1, String::new());
            }
            rows[index] = next;
            self.changed.store(true, TerminalOrder::Release);
        }
    }
}

#[path = "ordinary_terminal_ansi.rs"]
mod terminal_ansi;
#[path = "ordinary_terminal_progress.rs"]
mod terminal_progress;
const HIDDEN_LINE: &str = "[line hidden]";
fn terminal_line(line: &str) -> String {
    if line.len() > 1024
        || line.chars().any(|c| {
            c.is_control() && c != '\t'
                || matches!(c, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}')
        })
    {
        return HIDDEN_LINE.into();
    }
    let compact: String = line
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if [
        "password",
        "passwd",
        "passphrase",
        "credential",
        "secret",
        "apikey",
        "privatekey",
        "bearer",
        "authorization",
        "cookie",
        "token",
        "connectionstring",
        "accesskey",
        "sessionid",
        "githubpat",
        "sshkey",
        "clientkey",
        "xauth",
        "accountkey",
        "signature",
        "pwd",
    ]
    .iter()
    .any(|term| compact.contains(*term))
        || line.contains("://")
        || line.contains('@')
        || line
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '+' | '/'))
            .any(|word| {
                word.len() >= 48
                    || word.split(['_', '-', '/']).any(|s| s.len() >= 28)
                    || ["sk-", "ghp_", "gho_", "AKIA", "xoxb-", "eyJ"]
                        .iter()
                        .any(|prefix| word.starts_with(*prefix))
            })
    {
        return HIDDEN_LINE.into();
    }
    line.to_owned()
}

const SCROLLBACK_LINES: usize = 512;
const SCROLLBACK_BYTES: usize = 64 * 1024;
const SCROLLBACK_ROWS: usize = SCROLLBACK_LINES + 1; // optional omission marker

#[cfg(test)]
fn interactive_tail(text: &str, finished: bool) -> String {
    interactive_projection(text, finished, 80, 8192)
}

fn interactive_projection(text: &str, finished: bool, lines: usize, bytes: usize) -> String {
    if finished || text.ends_with('\n') || text.is_empty() {
        return terminal_projection(text, finished, lines, bytes);
    }
    // A delimiter can occur in the middle of a credential. Publish only
    // fixed hints, never the incomplete line or any part of the reply.
    let partial = terminal_ansi::plain(text.rsplit('\n').next().unwrap_or_default());
    let partial = partial.as_deref().unwrap_or_default().trim_end();
    let hint = if partial.ends_with("[y/N]") || partial.ends_with("(y/N)") {
        "[Possible yes/no prompt · y/N]"
    } else if partial.ends_with("[Y/n]") || partial.ends_with("(Y/n)") {
        "[Possible yes/no prompt · Y/n]"
    } else {
        "[Partial output hidden · The command may be waiting for input.]"
    };
    let Some((complete, _)) = text.rsplit_once('\n') else { return hint.to_owned() };
    // Use the same display limits for the hint and completed lines together.
    terminal_projection(&format!("{complete}\n{hint}"), true, lines, bytes)
}

#[cfg(test)]
fn terminal_tail(text: &str, finished: bool) -> String {
    terminal_projection(text, finished, 80, 8192)
}

fn terminal_projection(text: &str, finished: bool, max_lines: usize, max_bytes: usize) -> String {
    // Never reveal half a credential before the rest of its line arrives.
    let text = if finished {
        text
    } else {
        text.rsplit_once('\n').map_or("", |(body, _)| body)
    };
    let Some(plain) = terminal_ansi::plain(text) else {
        return "[output hidden · unsupported terminal controls]".into();
    };
    let text = plain.as_ref();
    // Erase markers are retained for progress validation. Check a separate
    // marker-free projection so a key header split across frames cannot evade
    // the whole-output key-material fence.
    if text.contains("-----BEGIN ") || (text.contains('\r') && text
        .replace("\x1b[2K", "").replace("\x1b[0K", "").replace("\x1b[K", "")
        .replace('\r', "").contains("-----BEGIN ")) {
        return "[output hidden · possible key material]".into();
    }
    let mut rows = Vec::new();
    let mut used = 0;
    for line in text.lines().rev() {
        let raw = line.strip_suffix('\r').unwrap_or(line);
        let line = if raw.contains('\r') {
            terminal_progress::latest(raw, |part| terminal_line(part) != HIDDEN_LINE)
                .unwrap_or(HIDDEN_LINE).to_owned()
        } else { terminal_line(raw) };
        if rows.len() == max_lines || used + line.len() + 1 > max_bytes.saturating_sub(32) {
            rows.push("[earlier output omitted]".into());
            break;
        }
        used += line.len() + 1;
        rows.push(line);
    }
    rows.reverse();
    rows.join("\n")
}

// Page only already-filtered lines. Index zero is the most recent page.
// Each retained line has already passed terminal_line's 1 KiB limit.
fn frozen_output_pages(text: &str) -> Vec<&str> {
    let mut pages = Vec::new();
    let mut end = text.len();
    let mut count = 0;
    let mut start = end;
    let boundaries = text.rmatch_indices('\n').map(|(i, _)| i + 1).chain(std::iter::once(0));
    for candidate in boundaries {
        if count != 0 && (count == 80 || end - candidate > 8192) {
            pages.push(&text[start..end]);
            end = start - 1; // separator before the retained page
            count = 0;
        }
        start = candidate;
        count += 1;
    }
    pages.push(&text[..end]);
    pages
}

// Preserve the omission marker's visibility on later frozen pages as well.
// A command can also print this text, so describe the marker rather than
// treating it as authoritative proof of truncation.
fn retained_output_has_omission(text: &str) -> bool {
    text.lines().next() == Some("[earlier output omitted]")
}

// Clip only the already-filtered snapshot; never reconstruct raw output.
fn terminal_render_tail(text: &str) -> String {
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    for line in text.lines().rev() {
        if rows.len() == 80 || bytes.saturating_add(line.len() + 1) > 8192 - 32 {
            rows.push("[earlier output omitted]");
            break;
        }
        bytes += line.len() + 1;
        rows.push(line);
    }
    rows.reverse();
    rows.join("\n")
}

fn matching_script<'a>(
    scripts: impl Iterator<Item = (&'a str, &'a str, bool)>,
    input: &str,
) -> Option<&'a str> {
    let mut found = scripts
        .filter(|(name, command, allowed)| *allowed && (*name == input || *command == input));
    let first = found.next()?;
    found.next().is_none().then_some(first.0)
}

// Search only the explicitly frozen, already-filtered view. Keep the query
// and position local to this UI; no extra transcript or raw output is retained.
#[derive(Clone)]
struct TerminalSource {
    // Keep the diagnostic anchor separate from the currently reviewed line.
    line: usize,
    inventory: Arc<SavedRefreshResult>,
    location: output_locations::Location,
    target: TerminalMatch,
    query: String,
    scope: Option<usize>,
    case_sensitive: bool,
}

fn adjacent_source_line(line: usize, next: bool) -> Option<usize> {
    if !(1..=9_999_999).contains(&line) {return None;}
    if next {line.checked_add(1).filter(|n| *n<=9_999_999)}
    else {line.checked_sub(1).filter(|n| *n>0)}
}

impl OrdinaryStartupView {
    fn terminal_source_valid(&self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>,
        request: &TerminalSource, cx: &Context<Self>) -> bool {
        if !self.terminal_snapshot_current(run) || !matches!(run.operation, "project check" | "validation profile") {
            return false;
        }
        let Some(find) = self.navigation.setup.terminal_find.as_ref() else { return false; };
        Arc::ptr_eq(view, &find.view) && find.scope == request.scope && find.case_sensitive == request.case_sensitive
            && find.input.read(cx).value().to_string() == request.query.as_str()
            && terminal_matches(view, &request.query, request.scope, request.case_sensitive).get(find.selected) == Some(&request.target)
            && self.navigation.refreshed_files.as_ref().is_some_and(|f|
                self.selected.as_ref() == Some(&f.owner) && Arc::ptr_eq(&f.result, &request.inventory)
                && f.result.revision == run.revision && f.browser.has_output_source(&request.location.path))
    }

    fn terminal_source_controls(&self, mut area: Div, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>,
        target: TerminalMatch, query: &str, scope: Option<usize>, text: &str, cx: &mut Context<Self>) -> Div {
        if !matches!(run.operation, "project check" | "validation profile") { return area; }
        let Some(location) = output_locations::locations(text, true, true, |_| true).pop() else { return area; };
        let Some(files) = self.navigation.refreshed_files.as_ref().filter(|f|
            self.selected.as_ref() == Some(&f.owner) && f.result.revision == run.revision
            && f.browser.has_output_source(&location.path)) else {
            return area.child("Source line unavailable. Refresh project files and include unchanged files for the same revision.");
        };
        let Some(find) = self.navigation.setup.terminal_find.as_ref() else { return area; };
        if let Some((req, result)) = find.source.as_ref().filter(|(req, _)|
            req.location == location && self.terminal_source_valid(run, view, req, cx)) {
            let held = req.clone();
            area = area.child(format!("{} · line {} · reviewed revision {}", location.path, req.line,
                files.result.revision.chars().take(12).collect::<String>()));
            if let Some(line) = result {
                area = area.child(reports::comparison_text_with_whitespace(
                    "ordinary.terminal.source.line", &location.path, line, false, false, cx));
            } else {
                area = area.child("Reading reviewed source…");
            }
            for (next, id, label) in [(false,"ordinary.terminal.source.previous","Previous source line"),
                (true,"ordinary.terminal.source.next","Next source line")] {
                let line=adjacent_source_line(req.line,next);
                let held=req.clone(); let run=run.clone(); let view=view.clone();
                area=area.child(Button::new(id).label(label).on_activate(self.busy() || result.is_none() || line.is_none(),
                    cx.listener(move |v,_,w,cx| {
                        let Some(line)=line else{return;};
                        if v.navigation.setup.terminal_find.as_ref().and_then(|f|f.source.as_ref())
                            .is_none_or(|(current,_)| !Arc::ptr_eq(current,&held)) {return;}
                        let mut next_request=(*held).clone(); next_request.line=line;
                        v.read_terminal_source(run.clone(),view.clone(),Arc::new(next_request),w,cx);
                    })));
            }
            return area.child(Button::new("ordinary.terminal.source.close").label("Close source line")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if let Some(find) = v.navigation.setup.terminal_find.as_mut().filter(|find|
                        find.source.as_ref().is_some_and(|(r, _)| Arc::ptr_eq(r, &held))) {
                        find.source = None;
                        cx.notify();
                    }
                })));
        }
        let label = format!("Review {} · line {}", location.path, location.line);
        let request = Arc::new(TerminalSource { line:location.line, inventory: files.result.clone(), target, query: query.into(), scope, location, case_sensitive: find.case_sensitive });
        let run = run.clone();
        let view = view.clone();
        area.child(Button::new("ordinary.terminal.source").label(label)
            .on_activate(self.busy(), cx.listener(move |v, _, w, cx| {
                v.read_terminal_source(run.clone(), view.clone(), request.clone(), w, cx);
            })))
    }

    fn read_terminal_source(&mut self, run: Arc<CommandTerminal>, view: Arc<Vec<String>>,
        request: Arc<TerminalSource>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.owns_terminal_find(&run, &view, w) || shortcuts::native_composition()
            || !self.terminal_source_valid(&run, &view, &request, cx) { return; }
        let Some(find) = self.navigation.setup.terminal_find.as_mut() else { return; };
        if find.source.as_ref().is_some_and(|(_, line)| line.is_none()) { return; }
        find.source = Some((request.clone(), None));
        let read = request.clone();
        let job = cx.background_executor().spawn(async move {
            // Diagnostic text is only a lookup key. The reviewed inventory
            // owns file resolution, content validation and revision checks.
            read.inventory.reviewed_output_line(&read.location.path, read.line,
                Instant::now() + Duration::from_secs(35))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                let valid = v.owns_terminal_find(&run, &view, w)
                    && v.terminal_source_valid(&run, &view, &request, cx);
                if let Some(find) = v.navigation.setup.terminal_find.as_mut().filter(|find|
                    find.source.as_ref().is_some_and(|(r, _)| Arc::ptr_eq(r, &request))) {
                    find.source = valid.then(|| (request, Some(match result {
                        Ok(line) if line.is_empty() => "(Empty line)".into(),
                        Ok(line) => terminal_line(&line),
                        Err(_) => "This line is unavailable or the source changed. Refresh project files if needed.".into(),
                    })));
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }
}

struct TerminalFind {
    page_from_end: usize,
    source: Option<(Arc<TerminalSource>, Option<String>)>,
    view: Arc<Vec<String>>,
    input: Entity<InputState>,
    result_focus: FocusHandle,
    result_anchor: ScrollAnchor,
    scope: Option<usize>,
    selected: usize,
    case_sensitive: bool,
    _subscription: Subscription,
    export: Option<(Arc<TerminalExportReview>, bool)>,
    interactive_owner: Option<Arc<CommandTerminal>>,
    _activation: Option<Subscription>,
}

impl TerminalFind {
    fn revoke_export(&mut self) {
        if let Some((review, _)) = self.export.take() { review.valid.store(false, TerminalOrder::Release); }
    }
}
impl Drop for TerminalFind {
    fn drop(&mut self) {
        self.revoke_export();
        if let Some(owner) = &self.interactive_owner {
            if let Ok(mut frozen) = owner.frozen.try_lock() {
                if frozen.as_ref().is_some_and(|view| Arc::ptr_eq(view, &self.view)) { *frozen = None; }
            }
        }
    }
}

struct TerminalExportReview {
    valid: TerminalFlag,
    scope: Option<usize>,
    body: String,
    expires: std::time::Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TerminalMatch {
    step: usize,
    line: usize,
    occurrence: usize,
}

const MAX_TERMINAL_MATCHES: usize = 4096;
fn terminal_matches(view: &[String], query: &str, scope: Option<usize>, case_sensitive: bool) -> Vec<TerminalMatch> {
    terminal_match_page(view,query,scope,case_sensitive).0
}

// One extra occurrence proves truncation without retaining an unbounded result.
fn terminal_match_page(view: &[String], query: &str, scope: Option<usize>, case_sensitive: bool) -> (Vec<TerminalMatch>, bool) {
    if query.trim().is_empty() || query.len() > 256 || query.chars().any(char::is_control) {
        return (Vec::new(),false);
    }
    let mut matches=Vec::new();
    for (step,text) in view.iter().take(8).enumerate().rev() {
        if scope.is_some_and(|chosen| chosen!=step) { continue; }
        for (line,value) in text.lines().take(SCROLLBACK_ROWS).enumerate() {
            if value.starts_with("[line hidden]") || value.starts_with("[output hidden") || value.starts_with("[earlier output omitted]") { continue; }
            for (occurrence,_) in terminal_match_spans(value, query, case_sensitive).into_iter().enumerate() {
                if matches.len()==MAX_TERMINAL_MATCHES { return (matches,true); }
                matches.push(TerminalMatch {step,line,occurrence});
            }
        }
    }
    (matches,false)
}

// Only a focused terminal search or result may consume these keys.
fn terminal_f3_direction(event:&KeyDownEvent) -> Option<bool> {
    let m=&event.keystroke.modifiers;
    if event.keystroke.key!="f3" || event.is_held || event.prefer_character_input
        || m.control || m.alt || m.platform || m.function { return None; }
    Some(m.shift)
}

// Search and exact copy share one map. String lowercase is contextual (for
// example Greek final sigma); a match may not bisect a lowercase expansion.
fn terminal_match_spans(line:&str, query:&str, case_sensitive:bool) -> Vec<(usize,usize)> {
    if query.is_empty() || query.len()>256 || line.len()>8192 { return Vec::new(); }
    if case_sensitive {
        return line.match_indices(query).take(MAX_TERMINAL_MATCHES + 1)
            .map(|(start, text)| (start, start + text.len())).collect();
    }
    let folded = line.to_lowercase();
    let needle = query.to_lowercase();
    let mut boundaries = Vec::new();
    let mut folded_offset = 0usize;
    for (offset, ch) in line.char_indices() {
        boundaries.push((folded_offset, offset));
        folded_offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    boundaries.push((folded_offset, line.len()));
    // Refuse to guess if contextual folding changes the expected byte length.
    if folded_offset != folded.len() { return Vec::new(); }
    folded.match_indices(&needle).filter_map(|(start, matched)| {
        let end = start + matched.len();
        let a = boundaries.binary_search_by_key(&start, |(fold,_)| *fold).ok()?;
        let b = boundaries.binary_search_by_key(&end, |(fold,_)| *fold).ok()?;
        Some((boundaries[a].1, boundaries[b].1))
    }).take(MAX_TERMINAL_MATCHES + 1).collect()
}

fn terminal_exact_match<'a>(line:&'a str, query:&str, case_sensitive:bool, occurrence:usize)->Option<&'a str> {
    let (start,end) = terminal_match_spans(line,query,case_sensitive).get(occurrence).copied()?;
    line.get(start..end)
}

// The frozen view already contains filtered display lines and omission markers.
// Never cross a step or the same bounded scrollback used by search.
fn terminal_match_context(view: &[String], target: TerminalMatch) -> Option<String> {
    if target.line >= SCROLLBACK_ROWS { return None; }
    let lines: Vec<_> = view.get(target.step)?.lines().take(SCROLLBACK_ROWS).collect();
    if target.line >= lines.len() { return None; }
    let start = target.line.saturating_sub(1);
    let end = (target.line + 2).min(lines.len());
    let context = lines[start..end].join("\n");
    (context.len() <= 24 * 1024).then_some(context)
}

// Context is derived only from the same already-filtered, bounded frozen step.
fn terminal_numbered_context(view: &[String], target: TerminalMatch) -> Option<String> {
    if target.line >= SCROLLBACK_ROWS { return None; }
    let lines: Vec<_> = view.get(target.step)?.lines().take(SCROLLBACK_ROWS).collect();
    if target.line >= lines.len() { return None; }
    let start=target.line.saturating_sub(1);
    let end=(target.line + 2).min(lines.len());
    let mut result=String::new();
    for (offset,line) in lines[start..end].iter().enumerate() {
        if !result.is_empty() { result.push('\n'); }
        let index=start+offset;
        result.push_str(&format!("{} {} · {}", if index==target.line { ">" } else { " " }, index+1, line));
    }
    (result.len() <= 24 * 1024).then_some(result)
}

// A queued key event must still address the exact rendered result.
fn terminal_keyboard_match_current(view:&[String], query:&str, scope:Option<usize>, case_sensitive:bool,
    selected:usize, expected:TerminalMatch) -> bool {
    terminal_matches(view,query,scope,case_sensitive).get(selected)==Some(&expected)
}

// A queued button action must still refer to the rendered search state.
fn terminal_search_state_current(expected_query:&str, expected_scope:Option<usize>, expected_case:bool, expected_selected:usize,
    query:&str, scope:Option<usize>, case_sensitive:bool, selected:usize) -> bool {
    expected_query == query && expected_scope == scope && expected_case == case_sensitive && expected_selected == selected
}

// Search only the filtered frozen snapshot; match positions wrap within scope.
fn terminal_next_match(selected: usize, count: usize, previous: bool) -> Option<usize> {
    if count == 0 { return None; }
    let selected=selected.min(count-1);
    Some(if previous { (selected+count-1)%count } else { (selected+1)%count })
}

fn terminal_search_navigation_allowed(native_composition: bool, marked: bool) -> bool {
    !native_composition && !marked
}

fn terminal_edge_match(count: usize, last: bool) -> Option<usize> {
    if count == 0 { None } else if last { Some(count - 1) } else { Some(0) }
}

impl OrdinaryStartupView {
    fn start_terminal_find(&mut self, run: Arc<CommandTerminal>, view: Arc<Vec<String>>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_terminal_snapshot(&run, w) || !run.frozen.try_lock().ok().is_some_and(|slot|
            slot.as_ref().is_some_and(|held| Arc::ptr_eq(held, &view))) { return; }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Find in filtered output")
            .validate(|s, _| s.len() <= 256 && !s.chars().any(char::is_control)));
        let owner = run.clone();
        let frozen = view.clone();
        let subscription = cx.subscribe_in(&input, w, move |this, field, event, window, cx| {
            if !this.owns_terminal_find(&owner, &frozen, window) ||
                this.navigation.setup.terminal_find.as_ref().is_none_or(|find| find.input.entity_id() != field.entity_id()) { return; }
            match event {
                InputEvent::Change => {
                    if let Some(find) = &mut this.navigation.setup.terminal_find { find.selected = 0; find.source = None; }
                    cx.notify();
                }
                InputEvent::PressEnter { secondary: false, shift } => {
                    this.move_terminal_match(&owner, &frozen, *shift, window, cx);
                }
                _ => {}
            }
        });
        let result_focus = cx.focus_handle();
        let result_anchor = ScrollAnchor::for_handle(self.keyboard.tools_scroll.clone());
        input.read(cx).focus_handle(cx).focus(w, cx);
        let interactive_owner = run.input.as_ref().map(|_| run.clone());
        let activation = interactive_owner.as_ref().map(|owner| {
            let owner=owner.clone(); let expected=view.clone();
            cx.observe_window_activation(w, move |v, window, cx| {
                if window.is_visible() && window.is_window_active() { return; }
                if v.navigation.setup.terminal.as_ref().is_some_and(|r| Arc::ptr_eq(r, &owner))
                    && v.navigation.setup.terminal_find.as_ref().is_some_and(|find| Arc::ptr_eq(&find.view, &expected)) {
                    v.navigation.setup.terminal_find=None; cx.notify();
                }
            })
        });
        self.navigation.setup.terminal_find = Some(TerminalFind {
            page_from_end: 0,
            view, input, result_focus, result_anchor, source: None, scope: None, selected: 0, case_sensitive: false,
            _subscription: subscription, export: None, interactive_owner, _activation: activation,
        });
        cx.notify();
    }

    fn owns_terminal_find(&self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, w: &Window) -> bool {
        self.owns_terminal_snapshot(run, w) && self.section == Section::Code && !self.closing && !self.opening
            && self.navigation.setup.terminal_find.as_ref().is_some_and(|find| Arc::ptr_eq(&find.view, view))
            && run.frozen.try_lock().ok().is_some_and(|slot| slot.as_ref().is_some_and(|held| Arc::ptr_eq(held, view)))
    }

    fn move_terminal_match(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, previous: bool,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_terminal_find(run, view, w) { return; }
        let Some(find) = &mut self.navigation.setup.terminal_find else { return; };
        if !terminal_search_navigation_allowed(shortcuts::native_composition(),
            find.input.update(cx, |input, cx| input.marked_text_range(w,cx).is_some())) { return; }
        let count = terminal_matches(view, &find.input.read(cx).value().to_string(), find.scope, find.case_sensitive).len();
        let Some(next)=terminal_next_match(find.selected,count,previous) else { return; };
        find.source = None;
        find.selected = next;
        find.result_anchor.scroll_to(w, cx);
        cx.notify();
    }

    fn jump_terminal_match(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, last: bool,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_terminal_find(run, view, w) || shortcuts::native_composition() { return; }
        let Some(find) = &mut self.navigation.setup.terminal_find else { return; };
        if find.input.update(cx, |input, cx| input.marked_text_range(w,cx).is_some()) { return; }
        let count = terminal_matches(view, &find.input.read(cx).value().to_string(), find.scope, find.case_sensitive).len();
        let Some(target) = terminal_edge_match(count, last) else { return; };
        find.source = None;
        find.selected = target;
        find.result_anchor.scroll_to(w, cx);
        cx.notify();
    }

    fn choose_terminal_step(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, scope: Option<usize>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_terminal_find(run, view, w) || scope.is_some_and(|step| step >= view.len()) { return; }
        let Some(find) = &mut self.navigation.setup.terminal_find else { return; };
        if !terminal_search_navigation_allowed(shortcuts::native_composition(),
            find.input.update(cx, |input, cx| input.marked_text_range(w,cx).is_some())) { return; }
        if find.scope == scope { return; }
        find.source = None;
        find.scope = scope;
        find.page_from_end = 0;
        find.selected = 0;
        find.revoke_export();
        cx.notify();
    }

    fn copy_terminal_match(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, query: &str,
        scope: Option<usize>, case_sensitive: bool, expected: TerminalMatch, w: &mut Window, cx: &mut Context<Self>) {
        if !terminal_copy_allowed(run.input.is_some()) || !self.owns_terminal_find(run, view, w) || shortcuts::native_composition() { return; }
        let Some(find) = &self.navigation.setup.terminal_find else { return; };
        if find.scope != scope || find.case_sensitive != case_sensitive || find.input.read(cx).value().to_string() != query
            || terminal_matches(view, query, scope, case_sensitive).get(find.selected) != Some(&expected) {
            return;
        }
        let Some(text) = view.get(expected.step).and_then(|row| row.lines().nth(expected.line)) else { return; };
        self.status = if super::feedback::copy_report(text.to_owned(), cx) {
            "Selected filtered line copied."
        } else { "Clipboard unavailable. Try copying again." }.into();
        cx.notify();
    }

    fn copy_terminal_context(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, query: &str,
        scope: Option<usize>, case_sensitive: bool, expected: TerminalMatch, w: &mut Window, cx: &mut Context<Self>) {
        if !terminal_copy_allowed(run.input.is_some()) || !self.owns_terminal_find(run, view, w) || shortcuts::native_composition() { return; }
        let Some(find) = &self.navigation.setup.terminal_find else { return; };
        if find.scope != scope || find.case_sensitive != case_sensitive || find.input.read(cx).value().to_string() != query
            || !terminal_keyboard_match_current(view, query, scope, case_sensitive, find.selected, expected) { return; }
        let input = find.input.clone();
        if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
        let Some(text) = terminal_match_context(view, expected) else { return; };
        self.status = if super::feedback::copy_report(text, cx) { "Selected filtered line and adjacent lines copied." }
            else { "Clipboard unavailable. Try copying again." }.into();
        cx.notify();
    }

    fn copy_terminal_exact_match(&mut self, run:&Arc<CommandTerminal>, view:&Arc<Vec<String>>, query:&str,
        scope:Option<usize>, case_sensitive:bool, expected:TerminalMatch, w:&mut Window, cx:&mut Context<Self>) {
        if !self.owns_terminal_find(run,view,w) || shortcuts::native_composition() {return;}
        let Some(find)=self.navigation.setup.terminal_find.as_ref() else {return;};
        if find.scope!=scope || find.case_sensitive!=case_sensitive || find.input.read(cx).value().to_string()!=query
            || !terminal_keyboard_match_current(view,query,scope,case_sensitive,find.selected,expected) {return;}
        let input=find.input.clone();
        if input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
        let Some(line)=view.get(expected.step).and_then(|row|row.lines().nth(expected.line)) else {return;};
        let Some(text)=terminal_exact_match(line,query,case_sensitive,expected.occurrence) else {return;};
        self.status=if super::feedback::copy_report(text.to_owned(),cx) {"Selected filtered match copied."}
            else {"Clipboard unavailable. Try copying again."}.into();
        cx.notify();
    }

    fn copy_terminal_matches(&mut self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, query: &str,
        scope: Option<usize>, case_sensitive: bool, expected: &[TerminalMatch], w: &mut Window, cx: &mut Context<Self>) {
        if !terminal_copy_allowed(run.input.is_some()) || !self.owns_terminal_find(run, view, w) || shortcuts::native_composition() { return; }
        let Some(find) = &self.navigation.setup.terminal_find else { return; };
        if find.scope != scope || find.case_sensitive != case_sensitive || find.input.read(cx).value().to_string() != query || expected.is_empty()
            || terminal_matches(view, query, scope, case_sensitive).as_slice() != expected { return; }
        let mut text = String::new();
        let mut previous_step = None;
        let mut previous_line = None;
        for found in expected {
            if previous_line == Some((found.step, found.line)) { continue; }
            previous_line = Some((found.step, found.line));
            if previous_step != Some(found.step) {
                let Some(name) = run.names.get(found.step) else { return; };
                if previous_step.is_some() { text.push('\n'); }
                text.push_str(&format!("> {name} · step {}\n", found.step + 1));
                previous_step = Some(found.step);
            }
            let Some(line) = view.get(found.step).and_then(|value| value.lines().nth(found.line)) else { return; };
            text.push_str(line);
            text.push('\n');
            if text.len() > 80 * 1024 {
                self.status = "Matching lines exceed the 80 KiB copy limit. Narrow the search or select one step.".into();
                cx.notify();
                return;
            }
        }
        let limited=terminal_match_page(view,query,scope,case_sensitive).1;
        self.status = if super::feedback::copy_report(text, cx) {
            if limited { "Copied lines from the first 4096 matching occurrences." }
            else { "Matching filtered lines copied." }
        } else { "Clipboard unavailable. Try copying again." }.into();
        cx.notify();
    }

    fn terminal_find_controls(&self, mut area: Div, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>, cx: &mut Context<Self>) -> Div {
        let Some(find) = &self.navigation.setup.terminal_find else { return area; };
        if !Arc::ptr_eq(&find.view, view) { return area; }
        let interactive = run.input.is_some();
        let query = find.input.read(cx).value().to_string();
        let scope = find.scope;
        let case_sensitive = find.case_sensitive;
        let (matches, limited) = terminal_match_page(view, &query, scope, case_sensitive);
        let selected = matches.get(find.selected).copied();
        let status = if query.trim().is_empty() { "Enter text to find matching lines.".to_owned() }
            else if selected.is_none() { "No matching visible lines.".to_owned() }
            else if limited { format!("Match {} of first {} occurrences; results limited", find.selected + 1, matches.len()) }
            else { format!("Match {} of {} occurrences", find.selected + 1, matches.len()) };
        let previous = run.clone();
        let previous_view = view.clone();
        let next = run.clone();
        let next_view = view.clone();
        let previous_query = query.clone();
        let next_query = query.clone();
        let rendered_selected = find.selected;
        let first_run=run.clone(); let first_view=view.clone(); let first_query=query.clone();
        let last_run=run.clone(); let last_view=view.clone(); let last_query=query.clone();
        let mut steps = div().id("ordinary.terminal.find.steps").role(Role::Group)
            .aria_label("Choose which frozen output step to display and search").flex().flex_wrap().gap_1();
        for choice in std::iter::once(None).chain((0..view.len().min(run.names.len())).map(Some)) {
            let target = run.clone();
            let frozen = view.clone();
            let label = match choice {
                None => "All steps".to_owned(),
                Some(step) => format!("Step {} · {}", step + 1, run.names[step]),
            };
            let label = if choice == scope { format!("{label} · selected") } else { label };
            let id = SharedString::from(match choice {
                None => "ordinary.terminal.find.step.all".to_owned(),
                Some(step) => format!("ordinary.terminal.find.step.{step}"),
            });
            steps = steps.child(Button::new(id).label(label).on_activate(false,
                cx.listener(move |this, _, w, cx| this.choose_terminal_step(&target, &frozen, choice, w, cx))));
        }
        let copy_all = run.clone();
        let copy_all_view = view.clone();
        let copy_all_query = query.clone();
        let copy_all_matches = matches.clone();
        let toggle_run = run.clone();
        let toggle_view = view.clone();
        let escape_run = run.clone();
        let escape_view = view.clone();
        let find_input=find.input.clone();
        let input_query=query.clone();
        area = area.child(steps).child(div().capture_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
            let m=&event.keystroke.modifiers;
            if shortcuts::native_composition() || !this.owns_terminal_find(&escape_run, &escape_view, w)
                || !find_input.read(cx).focus_handle(cx).is_focused(w)
                || find_input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) { return; }
            let Some(current)=this.navigation.setup.terminal_find.as_ref() else { return; };
            if current.input.entity_id()!=find_input.entity_id() || current.scope!=scope || current.case_sensitive!=case_sensitive
                || current.input.read(cx).value().to_string()!=input_query { return; }
            if let Some(previous)=terminal_f3_direction(event) {
                this.move_terminal_match(&escape_run,&escape_view,previous,w,cx);
                w.prevent_default(); cx.stop_propagation(); return;
            }
            if event.keystroke.key != "escape" || event.is_held || event.prefer_character_input || m.modified() { return; }
            if let Some(find)=this.navigation.setup.terminal_find.as_mut() {
                find.input.update(cx, |input, cx| input.set_value("", w, cx));
                find.selected=0; find.source=None;
            }
            w.prevent_default(); cx.stop_propagation(); cx.notify();
        })).child(Input::new(&find.input).aria_label("Find in frozen filtered output")))
            .child(Button::new("ordinary.terminal.find.case").label("Match case").toggled(case_sensitive)
                .on_activate(false, cx.listener(move |this, _, w, cx| {
                    if !this.owns_terminal_find(&toggle_run, &toggle_view, w) || shortcuts::native_composition() { return; }
                    if let Some(find)=this.navigation.setup.terminal_find.as_mut() {
                        if find.input.update(cx, |input,cx| input.marked_text_range(w,cx).is_some())
                            || find.case_sensitive != case_sensitive { return; }
                        find.case_sensitive = !case_sensitive; find.selected=0; find.source=None; cx.notify();
                    }
                })))
            .child(if interactive { "Enter or F3 for next · Shift+Enter or Shift+F3 for previous · results wrap · Escape clears search · Tab to a result for Up or Down." } else { "Enter or F3 for next · Shift+Enter or Shift+F3 for previous · results wrap · Escape clears search · Tab to a result for Up, Down or Ctrl+C." })
            .child(div().id("ordinary.terminal.find.status").role(Role::Status).child(status))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.terminal.find.first").label("First match")
                    .on_activate(matches.is_empty() || rendered_selected == 0, cx.listener(move |this, _, w, cx| {
                        if !this.navigation.setup.terminal_find.as_ref().is_some_and(|f| terminal_search_state_current(
                            &first_query, scope, case_sensitive, rendered_selected,
                            f.input.read(cx).value().as_ref(), f.scope, f.case_sensitive, f.selected)) { return; }
                        this.jump_terminal_match(&first_run, &first_view, false, w, cx)
                    })))
                .child(Button::new("ordinary.terminal.find.previous").label("Previous match")
                    .on_activate(matches.len() < 2, cx.listener(move |this, _, w, cx| {
                        if !this.navigation.setup.terminal_find.as_ref().is_some_and(|f| terminal_search_state_current(
                            &previous_query, scope, case_sensitive, rendered_selected,
                            f.input.read(cx).value().as_ref(), f.scope, f.case_sensitive, f.selected)) { return; }
                        this.move_terminal_match(&previous, &previous_view, true, w, cx)
                    })))
                .child(Button::new("ordinary.terminal.find.next").label("Next match")
                    .on_activate(matches.len() < 2, cx.listener(move |this, _, w, cx| {
                        if !this.navigation.setup.terminal_find.as_ref().is_some_and(|f| terminal_search_state_current(
                            &next_query, scope, case_sensitive, rendered_selected,
                            f.input.read(cx).value().as_ref(), f.scope, f.case_sensitive, f.selected)) { return; }
                        this.move_terminal_match(&next, &next_view, false, w, cx)
                    })))
                .child(Button::new("ordinary.terminal.find.last").label(if limited { "Last loaded match" } else { "Last match" })
                    .on_activate(matches.is_empty() || rendered_selected + 1 >= matches.len(), cx.listener(move |this, _, w, cx| {
                        if !this.navigation.setup.terminal_find.as_ref().is_some_and(|f| terminal_search_state_current(
                            &last_query, scope, case_sensitive, rendered_selected,
                            f.input.read(cx).value().as_ref(), f.scope, f.case_sensitive, f.selected)) { return; }
                        this.jump_terminal_match(&last_run, &last_view, true, w, cx)
                    }))));
        if !interactive {
            area = area
            .child(Button::new("ordinary.terminal.find.copy_matches").label(if limited { "Copy lines from first 4096 matching occurrences" } else { "Copy all matching filtered lines" })
                .on_activate(matches.is_empty(), cx.listener(move |this, _, w, cx|
                    this.copy_terminal_matches(&copy_all, &copy_all_view, &copy_all_query, scope, case_sensitive, &copy_all_matches, w, cx))));
        }
        if let Some(target) = selected {
            let Some(text) = view.get(target.step).and_then(|row| row.lines().nth(target.line)) else { return area; };
            if !interactive { area = self.terminal_source_controls(area, run, view, target, &query, scope, text, cx); }
            let keyboard = run.clone();
            let keyboard_view = view.clone();
            let keyboard_focus = find.result_focus.clone();
            let keyboard_query = query.clone();
            let copy = run.clone();
            let copy_view = view.clone();
            let query_for_copy = query.clone();
            let exact_run=run.clone(); let exact_view=view.clone(); let exact_query=query.clone();
            let context_run=run.clone(); let context_view=view.clone(); let context_query=query.clone();
            let context_available=terminal_match_context(view, target).is_some();
            let exact_available=terminal_exact_match(text,&query,case_sensitive,target.occurrence).is_some();
            let result = format!("{} · step {} · retained line {} · occurrence {} on line\n{}", run.names[target.step], target.step + 1, target.line + 1, target.occurrence + 1, text);
            let focus_run=run.clone();
            let focus_view=view.clone();
            let result_focus=find.result_focus.clone();
            let result_anchor=find.result_anchor.clone();
            let focus_anchor=result_anchor.clone();
            area = area.child(Button::new("ordinary.terminal.find.focus_result").label("Focus selected match")
                .on_activate(false, cx.listener(move |this, _, w, cx| {
                    if !this.owns_terminal_find(&focus_run, &focus_view, w) || shortcuts::native_composition() { return; }
                    if this.navigation.setup.terminal_find.as_ref().is_none_or(|f| f.result_focus != result_focus) { return; }
                    focus_anchor.scroll_to(w,cx);
                    result_focus.focus(w,cx);
                })))
                .child(div().id("ordinary.terminal.find.result").anchor_scroll(Some(result_anchor)).role(Role::Group)
                .aria_label(if interactive { "Selected filtered match. Use Up and Down to move." } else { "Selected filtered match. Use Up and Down to move, Control+C to copy." })
                .track_focus(&crate::accessibility::tab_target(&find.result_focus, true))
                .aria_value(result.clone()).font_family("Consolas").child(result)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                    let modifiers = &event.keystroke.modifiers;
                    if event.is_held || event.prefer_character_input || modifiers.alt || modifiers.platform || modifiers.function
                        || shortcuts::native_composition() || !keyboard_focus.is_focused(w)
                        || !this.owns_terminal_find(&keyboard, &keyboard_view, w) { return; }
                    let Some(find)=this.navigation.setup.terminal_find.as_ref() else { return; };
                    if find.result_focus != keyboard_focus || find.scope != scope || find.case_sensitive != case_sensitive
                        || find.input.read(cx).value().to_string() != keyboard_query
                        || !terminal_keyboard_match_current(&keyboard_view, &keyboard_query, scope, case_sensitive, find.selected, target) { return; }
                    let input=find.input.clone();
                    if input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) { return; }
                    if let Some(previous)=terminal_f3_direction(event) {
                        this.move_terminal_match(&keyboard,&keyboard_view,previous,w,cx);
                        w.prevent_default(); cx.stop_propagation(); return;
                    }
                    if modifiers.shift { return; }
                    match event.keystroke.key.as_str() {
                        "up" if !modifiers.control => this.move_terminal_match(&keyboard, &keyboard_view, true, w, cx),
                        "down" if !modifiers.control => this.move_terminal_match(&keyboard, &keyboard_view, false, w, cx),
                        "c" if modifiers.control && interactive => { w.prevent_default(); cx.stop_propagation(); return; }
                        "c" if modifiers.control && !interactive => this.copy_terminal_match(&keyboard, &keyboard_view, &query, scope, case_sensitive, target, w, cx),
                        _ => return,
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                })));
            area = area.child(Button::new("ordinary.terminal.find.copy_exact").label("Copy selected match")
                .on_activate(!exact_available, cx.listener(move |this, _, w, cx|
                    this.copy_terminal_exact_match(&exact_run,&exact_view,&exact_query,scope,case_sensitive,target,w,cx))));
            if interactive {
                if let Some(context)=terminal_numbered_context(view,target) {
                    area = area.child(div().id("ordinary.terminal.find.interactive-context").role(Role::Group)
                        .aria_label("Filtered lines around the selected match. Numbers are positions in this frozen view.")
                        .font_family("Consolas").child(context));
                }
                area = area.child("Copying uses only this selected filtered match. Check it for private information before copying.");
            } else { area = area
                .child(Button::new("ordinary.terminal.find.copy").label("Copy selected visible line")
                    .on_activate(false, cx.listener(move |this, _, w, cx|
                        this.copy_terminal_match(&copy, &copy_view, &query_for_copy, scope, case_sensitive, target, w, cx))))
                .child(Button::new("ordinary.terminal.find.copy_context").label("Copy selected line with adjacent lines")
                    .on_activate(!context_available, cx.listener(move |this, _, w, cx|
                        this.copy_terminal_context(&context_run, &context_view, &context_query, scope, case_sensitive, target, w, cx)))); }
        }
        area
    }

    fn review_terminal_command(&mut self, plan: &Arc<SavedProjectChecks>, input: &Entity<InputState>,
        w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.opening || self.section != Section::Code
            || self.navigation.unknown || !self.displayed_checks(plan)
            || self.navigation.setup.terminal_input.as_ref() != Some(input)
            || self.navigation.setup.validation.as_slice() != plan.validation()
            || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
            || input.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
        let value = input.read(cx).value().to_string();
        let Some(name) = matching_script(plan.scripts(), &value).map(str::to_owned) else {
            self.status = "Enter a unique runnable script name or its exact listed Node command.".into();
            cx.notify();
            return;
        };
        let plan = plan.clone();
        self.choose_local_check(&format!("script:{name}"), move |_, _, _, node, s, d|
            plan.review_script(&name, node, s, d), w, cx);
    }

    fn terminal_prompt(
        &self,
        mut panel: Div,
        plan: &Arc<SavedProjectChecks>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if !plan.has_task() {
            return panel;
        }
        let plan = plan.clone();
        let Some(input) = self.navigation.setup.terminal_input.clone() else {
            return panel.child(
                Button::new("ordinary.terminal.open")
                    .label("Open managed terminal")
                    .on_activate(
                        disabled,
                        cx.listener(move |v, _, w, cx| {
                            if v.busy()
                                || !v.displayed_checks(&plan)
                                || v.navigation.setup.terminal_input.is_some()
                            {
                                return;
                            }
                            let input = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .placeholder("Script name or exact declared Node command")
                                    .validate(|s, _| {
                                        s.len() <= 8192 && !s.chars().any(char::is_control)
                                    })
                            });
                            input.read(cx).focus_handle(cx).focus(w, cx);
                            v.navigation.setup.terminal_input = Some(input);
                            cx.notify();
                        }),
                    ),
            );
        };
        let close = input.clone();
        let keyboard = input.clone();
        let keyboard_plan = plan.clone();
        panel = panel.child("Managed terminal · Enter one listed direct Node script name or its exact command. Ctrl+Enter opens command review. Use Add project action for another direct Node command. Line input is optional at review. Shells and npm hooks are unavailable.")
            .child(div().w_full().capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                if !terminal_submit_key(event) || !keyboard.read(cx).focus_handle(cx).is_focused(w)
                    || shortcuts::native_composition()
                    || keyboard.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
                w.prevent_default();
                cx.stop_propagation();
                if !disabled && !event.is_held {
                    v.review_terminal_command(&keyboard_plan,&keyboard,w,cx);
                }
            })).child(Input::new(&input).aria_label("Declared project command").disabled(disabled)))
            .child(Button::new("ordinary.terminal.review").label("Review terminal command…")
                .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                    v.review_terminal_command(&plan,&input,w,cx);
                })))
            .child(Button::new("ordinary.terminal.dismiss").label("Close command prompt")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.navigation.setup.terminal_input.as_ref() == Some(&close) {
                        v.navigation.setup.terminal_input = None;
                        cx.notify();
                    }
                })));
        panel
    }

    fn terminal_line_editor(w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        cx.new(|cx| InputState::new(w, cx).placeholder("Reply to the running command")
            .validate(|s, _| s.len() <= 1024 && !s.chars().any(|c|
                c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))))
    }

    fn owns_terminal_input(&self, run: &Arc<CommandTerminal>, field: &Entity<InputState>, w: &Window) -> bool {
        let setup = &self.navigation.setup;
        !self.closing && !self.opening && self.section == Section::Code
            && self.selected.as_ref() == Some(&run.owner) && self.selected == self.saved.sidebar.active
            && self.saved.generation == run.generation && self.navigation.writing
            && setup.cancel.as_ref().is_some_and(|flag| !flag.load(TerminalOrder::Acquire))
            && setup.terminal.as_ref().is_some_and(|t| Arc::ptr_eq(t, run))
            && setup.stdin_field.as_ref() == Some(field) && w.is_visible() && w.is_window_active()
            && terminal_input_unfrozen(run.frozen.try_lock().ok().map(|slot|slot.is_some()))
    }

    /// Consume clipboard input locally. Multiline text only enters the draft
    /// after explicit selection; this method never writes to the command.
    fn review_terminal_paste(&mut self, run:&Arc<CommandTerminal>, field:&Entity<InputState>,
        w:&mut Window, cx:&mut Context<Self>)->bool {
        self.navigation.setup.paste_review=None;
        if !self.owns_terminal_input(run,field,w) || !field.read(cx).focus_handle(cx).is_focused(w)
            || shortcuts::native_composition() || field.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return true;}
        let Some(text)=cx.read_from_clipboard().and_then(|c|c.text()) else {return true;};
        let raw=zeroize::Zeroizing::new(text);
        if raw.len()>4096 {self.status="Clipboard text exceeds the review limit.".into();cx.notify();return true;}
        if !raw.contains(['\r','\n']) {
            if terminal_paste_line_valid(&raw) && field.read(cx).value().len().saturating_add(raw.len())<=1024 {
                field.update(cx,|i,cx|i.replace_text_in_range(None,&raw,w,cx));
            } else {self.status="Clipboard text cannot be inserted into this line.".into();cx.notify();}
            return true;
        }
        let normalized=zeroize::Zeroizing::new(raw.replace("\r\n","\n"));
        if normalized.contains('\r') || normalized.split('\n').count()>64
            || normalized.split('\n').any(|line|!terminal_paste_line_valid(line)) {
            self.status="Clipboard text contains unsupported lines or exceeds the review limit.".into();cx.notify();return true;
        }
        let identity=Arc::new(());
        let focus=cx.focus_handle();
        let focus_id=identity.clone();
        let focus_out=cx.on_focus_out(&focus,w,move |v,_,_,cx| {
            if v.navigation.setup.paste_review.as_ref().is_some_and(|r|Arc::ptr_eq(&r.identity,&focus_id)) {
                v.navigation.setup.paste_review=None; cx.notify();
            }
        });
        let activation_id=identity.clone();
        let activation=cx.observe_window_activation(w,move |v,w,cx| {
            if (!w.is_visible() || !w.is_window_active()) && v.navigation.setup.paste_review.as_ref().is_some_and(|r|Arc::ptr_eq(&r.identity,&activation_id)) {
                v.navigation.setup.paste_review=None; cx.notify();
            }
        });
        let deferred_id=identity.clone();
        self.navigation.setup.paste_review=Some(TerminalPasteReview {run:run.clone(),field:field.clone(),text:normalized,selected:0,
            identity,focus:focus.clone(),_focus_out:focus_out,_activation:activation});
        cx.defer_in(w,move |v,w,cx| {
            let Some(review)=v.navigation.setup.paste_review.as_ref().filter(|r|Arc::ptr_eq(&r.identity,&deferred_id)) else {return;};
            if v.owns_terminal_input(&review.run,&review.field,w)
                && review.field.read(cx).focus_handle(cx).is_focused(w)
                && !shortcuts::native_composition()
                && !review.field.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {
                focus.focus(w,cx);
            } else { v.navigation.setup.paste_review=None; cx.notify(); }
        });
        self.status="Review the clipboard lines before inserting one into the draft.".into();cx.notify();true
    }

    fn send_terminal_line(&mut self, run: &Arc<CommandTerminal>, field: &Entity<InputState>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !terminal_input_action_allowed(self.owns_terminal_input(run,field,w),
            self.navigation.setup.paste_review.is_some(), shortcuts::native_composition())
            || field.update(cx, |input,cx| input.marked_text_range(w,cx).is_some()) { return; }
        let Some(input) = &run.input else { return };
        if input.send_line(field.read(cx).value().as_ref()) {
            // Drop the old editor and its undo history with each send.
            let next = Self::terminal_line_editor(w, cx);
            if !input.closed() { next.read(cx).focus_handle(cx).focus(w, cx); }
            self.navigation.setup.stdin_field = Some(next);
            self.status = "Line queued for the reviewed command.".into();
        } else {
            self.status = "Line not queued. Check the remaining input budget and command status.".into();
        }
        cx.notify();
    }

    fn end_terminal_input(&mut self, run: &Arc<CommandTerminal>, field: &Entity<InputState>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !terminal_input_action_allowed(self.owns_terminal_input(run,field,w),
            self.navigation.setup.paste_review.is_some(), shortcuts::native_composition())
            || field.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) { return; }
        if run.console || run.input.as_ref().is_some_and(|input| input.is_console()) {
            self.status = "Console input has no reliable EOF. Use Stop this command.".into();
        } else if !field.read(cx).value().is_empty() {
            self.status = "Send or clear the unsent line before ending input.".into();
        } else if let Some(input) = &run.input {
            input.request_eof();
            self.navigation.setup.stdin_field = None;
            self.status = "Input will close after any queued line.".into();
        }
        cx.notify();
    }

    // Consume every terminal paste before the default clipboard reader. The
    // reviewed path owns the captured snapshot and never sends it directly.
    fn route_terminal_paste(&mut self, run: &Arc<CommandTerminal>, field: &Entity<InputState>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_terminal_input(run, field, w) || shortcuts::native_composition()
            || field.update(cx, |input,cx| input.marked_text_range(w,cx).is_some()) { return; }
        let _ = self.review_terminal_paste(run, field, w, cx);
    }

    fn terminal_input_controls(&self, area: Div, run: &Arc<CommandTerminal>, cx: &mut Context<Self>) -> Div {
        let setup = &self.navigation.setup;
        let Some(input) = &run.input else { return area; };
        let Some(progress) = input.progress() else { return area.child("Input status unavailable."); };
        let console = run.console || input.is_console();
        let state = if progress.unfinished { "Last line write not confirmed. Do not retry automatically." }
            else if progress.queued && progress.closed { "Closing after the queued line." }
            else if progress.queued { "Writing a queued line." }
            else if progress.closed { "Line input closed." }
            else if progress.ready { "Ready for input." }
            else { "Waiting for the command." };
        let area = area.child(div().id("ordinary.terminal.input.progress").role(Role::Status)
            .child(format!("{state} Completed pipe writes: {}. Child receipt is not confirmed.", progress.lines_written)));
        let Some(field) = &setup.stdin_field else { return area; };
        if run.frozen.try_lock().ok().is_none_or(|slot|slot.is_some()) {
            return area.child("Input is paused while reviewing frozen output. Show latest output to continue. The command keeps running.");
        }
        if progress.closed || setup.cancel.as_ref().is_none_or(|stop| stop.load(TerminalOrder::Acquire)) {
            if field.read(cx).value().is_empty() { return area; }
            let frozen = field.clone();
            let owner = run.clone();
            let discard = field.clone();
            let target = run.clone();
            return area.child("An unsent line remains in this terminal only. Closing it or changing projects discards the line.")
                .child(Button::new("ordinary.terminal.unsent.copy").label("Copy unsent line")
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if !v.owns_unsent_line(&owner, &frozen, w, cx) { return; }
                        let text = frozen.read(cx).value().to_string();
                        v.status = if super::feedback::copy_report(text, cx) {
                            "Unsent line copied to the system clipboard."
                        } else { "Clipboard unavailable." }.into();
                        cx.notify();
                    })))
                .child(Button::new("ordinary.terminal.unsent.discard").label("Discard unsent line")
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if !v.owns_unsent_line(&target, &discard, w, cx) { return; }
                        v.navigation.setup.stdin_field = None;
                        cx.notify();
                    })));
        }
        if let Some(review)=setup.paste_review.as_ref().filter(|r|Arc::ptr_eq(&r.run,run) && r.field==*field) {
            let count=review.text.split('\n').count();
            let line=review.text.split('\n').nth(review.selected).unwrap_or("").to_owned();
            let selected=review.selected; let target=run.clone(); let editor=field.clone();
            let insert_identity=review.identity.clone(); let previous_identity=review.identity.clone(); let next_identity=review.identity.clone(); let discard_identity=review.identity.clone();
            let previous=run.clone(); let previous_field=field.clone();
            let next=run.clone(); let next_field=field.clone();
            return area.child(div().id("ordinary.terminal.paste.review").role(Role::Group)
                .track_focus(&crate::accessibility::tab_target(&review.focus, true))
                .aria_label("Review clipboard lines").child("Clipboard lines may contain sensitive information. Running pasted shell commands can destroy files or change your system. Choose one line to insert into the draft; nothing is sent automatically.")
                .child(format!("Line {} of {}",selected+1,count)).child(line)
                .child(Button::new("ordinary.terminal.paste.previous").label("Previous clipboard line").on_activate(selected==0,cx.listener(move|v,_,w,cx|{
                    if v.navigation.setup.paste_review.as_ref().is_none_or(|r|!Arc::ptr_eq(&r.identity,&previous_identity)) {return;}
                    if !v.owns_terminal_input(&previous,&previous_field,w) {v.navigation.setup.paste_review=None;cx.notify();return;}
                    if let Some(r)=v.navigation.setup.paste_review.as_mut().filter(|r|Arc::ptr_eq(&r.run,&previous) && r.field==previous_field && Arc::ptr_eq(&r.identity,&previous_identity) && r.selected==selected){r.selected=r.selected.saturating_sub(1);cx.notify();}
                })))
                .child(Button::new("ordinary.terminal.paste.next").label("Next clipboard line").on_activate(selected+1>=count,cx.listener(move|v,_,w,cx|{
                    if v.navigation.setup.paste_review.as_ref().is_none_or(|r|!Arc::ptr_eq(&r.identity,&next_identity)) {return;}
                    if !v.owns_terminal_input(&next,&next_field,w) {v.navigation.setup.paste_review=None;cx.notify();return;}
                    if let Some(r)=v.navigation.setup.paste_review.as_mut().filter(|r|Arc::ptr_eq(&r.run,&next) && r.field==next_field && Arc::ptr_eq(&r.identity,&next_identity) && r.selected==selected){r.selected+=1;cx.notify();}
                })))
                .child(Button::new("ordinary.terminal.paste.insert").label("Insert selected line into draft")
                    .on_activate(false,cx.listener(move|v,_,w,cx|{
                        if v.navigation.setup.paste_review.as_ref().is_none_or(|r| !Arc::ptr_eq(&r.identity,&insert_identity)) {return;}
                        let Some(review)=v.navigation.setup.paste_review.take() else{return;};
                        if !Arc::ptr_eq(&review.run,&target) || review.field!=editor || review.selected!=selected
                            || !v.owns_terminal_input(&target,&editor,w) || shortcuts::native_composition()
                            || !(review.focus.is_focused(w) || review.focus.contains_focused(w,cx))
                            || editor.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) || !editor.read(cx).value().is_empty() {cx.notify();return;}
                        let Some(line)=review.text.split('\n').nth(selected).filter(|s|terminal_paste_line_valid(s)) else {cx.notify();return;};
                        editor.update(cx,|i,cx|i.set_value(line,w,cx));
                        // The editor is remounted on the next render. Restore
                        // focus only if no newer interaction took it elsewhere.
                        let prior=w.focused(cx); let focus_run=target.clone(); let focus_editor=editor.clone();
                        cx.defer_in(w,move |view,w,cx| {
                            if view.navigation.setup.paste_review.is_none() && view.owns_terminal_input(&focus_run,&focus_editor,w)
                                && !shortcuts::native_composition() && (w.focused(cx).is_none() || w.focused(cx)==prior) {
                                focus_editor.read(cx).focus_handle(cx).focus(w,cx);
                            }
                        });
                        v.status="Selected line inserted into the draft. Nothing was sent.".into();cx.notify();
                    })))
                .child(Button::new("ordinary.terminal.paste.discard").label("Discard clipboard review").on_activate(false,cx.listener(move |v,_,_,cx|{if v.navigation.setup.paste_review.as_ref().is_some_and(|r|Arc::ptr_eq(&r.identity,&discard_identity)){v.navigation.setup.paste_review=None;cx.notify();}}))));
        }
        let send = run.clone();
        let eof = run.clone();
        let active = field.clone();
        let ending = field.clone();
        let keyboard = field.clone();
        let keyboard_run = run.clone();
        let paste_field = field.clone();
        let paste_run = run.clone();
        area.child(format!("Ctrl+Enter sends one line. {} Remaining: {} lines and {} bytes including newlines. Next line: up to {} UTF-8 bytes.",
            if console { "Console mode can echo input; never enter secrets. EOF is unavailable; use Stop this command." } else { "Ctrl+D ends input on an empty line." },
            progress.remaining_lines, progress.remaining_bytes, progress.remaining_bytes.saturating_sub(1).min(1024)))
            .child(div().w_full()
            .capture_action(cx.listener(move |v, _: &gpui_kit::base::input::Paste, w, cx| {
                // A Paste action captured from this editor must never fall
                // through, even if a menu or stale run has moved focus away.
                cx.stop_propagation();
                if !paste_field.read(cx).focus_handle(cx).is_focused(w) { return; }
                v.route_terminal_paste(&paste_run, &paste_field, w, cx);
            }))
            .capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if terminal_paste_binding(key) && !event.prefer_character_input
                    && keyboard.read(cx).focus_handle(cx).is_focused(w) {
                    w.prevent_default(); cx.stop_propagation();
                    if !event.is_held { v.route_terminal_paste(&keyboard_run, &keyboard, w, cx); }
                    return;
                }
                let end = !console && key.key == "d" && key.modifiers.control && !key.modifiers.shift
                    && !key.modifiers.alt && !key.modifiers.platform && !event.prefer_character_input;
                if !(terminal_submit_key(event) || end) || !keyboard.read(cx).focus_handle(cx).is_focused(w)
                    || shortcuts::native_composition()
                    || keyboard.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
                w.prevent_default();
                cx.stop_propagation();
                if event.is_held { return; }
                if end { v.end_terminal_input(&keyboard_run, &keyboard, w, cx); }
                else { v.send_terminal_line(&keyboard_run,&keyboard,w,cx); }
            })).child(Input::new(field).aria_label("Command line input")))
            .child(Button::new("ordinary.terminal.send").label("Send line")
                .on_activate(!progress.ready, cx.listener(move |v, _, w, cx| {
                    v.send_terminal_line(&send,&active,w,cx);
                })))
            .child(Button::new("ordinary.terminal.eof").label(if console { "End input unavailable in console mode" } else { "End input" })
                .on_activate(console, cx.listener(move |v, _, w, cx| {
                    v.end_terminal_input(&eof, &ending, w, cx);
                })))
    }

    fn owns_terminal_snapshot(&self, run: &Arc<CommandTerminal>, w: &Window) -> bool {
        self.terminal_owner_current(run) && w.is_visible() && w.is_window_active()
    }

    fn owns_unsent_line(&self, run: &Arc<CommandTerminal>, field: &Entity<InputState>, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.terminal_owner_current(run) && w.is_visible() && w.is_window_active()
            && run.input.as_ref().is_some_and(|input| input.closed())
            && self.navigation.setup.stdin_field.as_ref() == Some(field)
            && !shortcuts::native_composition()
            && !field.update(cx, |input, cx| input.marked_text_range(w,cx).is_some())
    }

    fn terminal_snapshot_current(&self, run: &Arc<CommandTerminal>) -> bool {
        run.input.is_none() && self.terminal_owner_current(run)
    }

    fn terminal_owner_current(&self, run: &Arc<CommandTerminal>) -> bool {
        self.section == Section::Code && !self.closing && !self.opening
            && self.selected == self.saved.sidebar.active
            && self.saved.generation == run.generation
            && self.navigation.setup.terminal.as_ref().is_some_and(|t| Arc::ptr_eq(t, run))
            && self.selected.as_ref().is_some_and(|s| s.project_id == run.owner.project_id
                && s.task_id.as_ref() == run.owner.task_id.as_ref().or_else(|| run.created_task.get()))
    }

    fn terminal_export_current(&self, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>,
        review: &Arc<TerminalExportReview>, saving: bool) -> bool {
        self.terminal_snapshot_current(run)
            && review.valid.load(TerminalOrder::Acquire)
            && std::time::Instant::now() < review.expires
            && self.navigation.setup.terminal_find.as_ref().is_some_and(|find|
                Arc::ptr_eq(&find.view, view) && find.scope == review.scope
                && find.export.as_ref().is_some_and(|(current, busy)|
                    Arc::ptr_eq(current, review) && *busy == saving))
            && run.frozen.try_lock().ok().is_some_and(|slot|
                slot.as_ref().is_some_and(|held| Arc::ptr_eq(held, view)))
    }

    fn terminal_export_controls(&self, mut area: Div, run: &Arc<CommandTerminal>, view: &Arc<Vec<String>>,
        scope: Option<usize>, cx: &mut Context<Self>) -> Div {
        let Some(find) = self.navigation.setup.terminal_find.as_ref().filter(|f| Arc::ptr_eq(&f.view, view)) else { return area; };
        if let Some((review, busy)) = &find.export {
            if *busy {
                return area.child(div().id("ordinary.terminal.export.saving").role(Role::Status)
                    .child("Saving reviewed frozen output…"));
            }
            if self.terminal_export_current(run, view, review, false) {
                let owner = run.clone();
                let frozen = view.clone();
                let accepted = review.clone();
                let cancelled = review.clone();
                return area.child(div().id("ordinary.terminal.export.review").role(Role::Group)
                    .child(format!("Review plain-text export · {} · {} UTF-8 bytes",
                        scope.map_or_else(|| "All frozen steps".to_owned(), |step| format!("Frozen step {}", step + 1)),
                        review.body.len()))
                    .child("Save the exact filtered output displayed above, including any omission markers. Search results do not limit this export. Filtering can miss secrets. Inspect all selected output before saving it to a new local file. If cancellation or an error occurs during writing, the chosen file may contain partial or complete output; check it before retrying.")
                    .child(Button::new("ordinary.terminal.export.confirm").label("Choose new text file")
                        .on_activate(false, cx.listener(move |v, _, w, cx| {
                            v.save_terminal_export(owner.clone(), frozen.clone(), accepted.clone(), w, cx);
                        })))
                    .child(Button::new("ordinary.terminal.export.cancel").label("Cancel export review")
                        .on_activate(false, cx.listener(move |v, _, _, cx| {
                            if let Some(find) = v.navigation.setup.terminal_find.as_mut() {
                                if find.export.as_ref().is_some_and(|(held, busy)| !*busy && Arc::ptr_eq(held, &cancelled)) {
                                    find.revoke_export();
                                    cx.notify();
                                }
                            }
                        }))));
            }
        }
        let owner = run.clone();
        let frozen = view.clone();
        area = area.child(Button::new("ordinary.terminal.export.review.open").label("Review frozen output export")
            .on_activate(false, cx.listener(move |v, _, w, cx| {
                if !v.owns_terminal_find(&owner, &frozen, w) || shortcuts::native_composition() { return; }
                let Some(find) = v.navigation.setup.terminal_find.as_mut() else { return; };
                if find.scope != scope || find.export.as_ref().is_some_and(|(_, busy)| *busy) { return; }
                let Some(body) = owner.frozen.try_lock().ok().and_then(|slot|
                    reviewed_terminal_scope_text(slot.as_ref(), &frozen, &owner.names, scope)) else { return; };
                if body.is_empty() || body.len() > 80 * 1024 {
                    v.status = "Output exceeds the 80 KiB export limit or is empty. Select one step and try again.".into();
                    cx.notify();
                    return;
                }
                find.revoke_export();
                find.export = Some((Arc::new(TerminalExportReview {
                    valid: TerminalFlag::new(true), scope, body, expires: std::time::Instant::now() + std::time::Duration::from_secs(120),
                }), false));
                cx.notify();
            })));
        area
    }

    fn save_terminal_export(&mut self, run: Arc<CommandTerminal>, view: Arc<Vec<String>>,
        review: Arc<TerminalExportReview>, w: &mut Window, cx: &mut Context<Self>) {
        use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
        use musebench_platform::services::{FileFilter, FilePurpose, PlatformOutcome, PlatformRequest};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::{io::Write, time::Duration};
        if !self.owns_terminal_find(&run, &view, w) || shortcuts::native_composition()
            || !self.terminal_export_current(&run, &view, &review, false) { return; }
        let Ok(RawWindowHandle::Win32(hwnd)) = w.window_handle().map(|handle| handle.as_raw()) else { return; };
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let serial = SERIAL.fetch_add(1, TerminalOrder::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(hwnd.hwnd.get() as usize, serial, format!("terminal-export-{serial}")) else {
            self.status = "Save dialog unavailable.".into();
            cx.notify();
            return;
        };
        let request = PlatformRequest::PickSave {
            purpose: FilePurpose::CodeTerminalOutput,
            suggested_name: "MuseBench-terminal-output.txt".into(),
            filters: vec![FileFilter { name: "Plain text (UTF-8)".into(), extensions: vec!["txt".into()] }],
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, w, cx, None) else {
            runtime.revoke();
            self.status = "Save dialog unavailable.".into();
            cx.notify();
            return;
        };
        if let Some(find) = self.navigation.setup.terminal_find.as_mut() {
            find.export = Some((review.clone(), true));
        }
        let watch_run = run.clone();
        let watch_view = view.clone();
        let watch_review = review.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(30)).await;
                let current = this.update(cx, |v, _| v.terminal_export_current(&watch_run, &watch_view, &watch_review, true)).unwrap_or(false);
                if !current {
                    watch_review.valid.store(false, TerminalOrder::Release);
                    break;
                }
            }
        }).detach();
        cx.spawn_in(w, async move |this, cx| {
            let current = |this: &gpui_kit::WeakEntity<Self>, cx: &mut gpui_kit::AsyncWindowContext| {
                this.update(cx, |v, _| v.terminal_export_current(&run, &view, &review, true)).unwrap_or(false)
            };
            let (accepted, reply) = loop {
                let valid = current(&this, cx);
                if !valid { review.valid.store(false, TerminalOrder::Release); let _ = runtime.set_document_epoch(2); }
                match modal.request.reply.poll() {
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(40)).await,
                    result => break (valid, result),
                }
            };
            let restored = this.update_in(cx, |_, w, cx|
                modal.finish(&mut runtime, if accepted { 1 } else { 2 }, w, cx))
                .is_ok_and(|result| result.is_ok_and(|done| done.current));
            let result = async {
                if !accepted || !restored || !current(&this, cx) { return Err("Terminal export cancelled."); }
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) = reply else {
                    return Err("Terminal export cancelled.");
                };
                if !grant.is_current() || !current(&this, cx) { return Err("Terminal export cancelled."); }
                let pending = runtime.consume_code_terminal_output(grant.clone()).map_err(|_| "The chosen destination is unavailable.")?;
                let mut file = loop {
                    if !grant.is_current() || !current(&this, cx) {
                        let _ = runtime.set_document_epoch(2);
                        return Err("Terminal export cancelled. An empty output file may remain.");
                    }
                    match pending.poll() {
                        Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                        Ok(Some(Ok(file))) => break file,
                        _ => return Err("The new destination is unavailable. Check whether an empty output file was created."),
                    }
                };
                let admitted = this.update_in(cx, |v, w, _|
                    v.terminal_export_current(&run, &view, &review, true) && w.is_visible() && w.is_window_active())
                    .unwrap_or(false);
                if !admitted || !grant.is_current() {
                    return Err("Terminal export cancelled. An empty output file may remain.");
                }
                let payload = review.clone();
                let staging_grant = grant.clone();
                let file = cx.background_executor().spawn(async move {
                    if !payload.valid.load(TerminalOrder::Acquire) || !staging_grant.is_current() || std::time::Instant::now() >= payload.expires { return Err(()); }
                    file.write_all(payload.body.as_bytes()).map_err(|_| ())?;
                    file.sync_all().map_err(|_| ())?;
                    Ok(file)
                }).await.map_err(|_| "Terminal export could not be confirmed. Check the chosen file before trying again.")?;
                // The UI owner serializes selection, focus, scope and revocation
                // with the final single-use commit decision. Once admitted, a
                // later cancellation cannot recall the background publication.
                let commit = this.update_in(cx, |v, w, _| {
                    v.terminal_export_current(&run, &view, &review, true)
                        && w.is_visible() && w.is_window_active() && grant.is_current()
                        && review.valid.compare_exchange(true, false, TerminalOrder::AcqRel, TerminalOrder::Acquire).is_ok()
                }).unwrap_or(false);
                if !commit { return Err("Terminal export cancelled. Check the chosen file before trying again."); }
                let bytes = review.body.len();
                cx.background_executor().spawn(async move {
                    musebench_platform::windows_services::commit_terminal_output(file).map_err(|_| ())?;
                    Ok::<usize, ()>(bytes)
                }).await.map_err(|_| "Terminal export could not be confirmed. Check the chosen file before trying again.")
            }.await;
            runtime.revoke();
            while matches!(runtime.poll_closed(), Ok(false)) {
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _ = this.update(cx, |v, cx| {
                let owner_current = v.terminal_snapshot_current(&run);
                if let Some(find) = v.navigation.setup.terminal_find.as_mut() {
                    if Arc::ptr_eq(&find.view, &view) && find.export.as_ref().is_some_and(|(held, busy)| *busy && Arc::ptr_eq(held, &review)) {
                        find.revoke_export();
                        if owner_current {
                            v.status = match result {
                                Ok(bytes) => format!("Saved {bytes} bytes of reviewed frozen output."),
                                Err(message) => message.to_owned(),
                            }.into();
                        }
                        cx.notify();
                    }
                }
            });
        }).detach();
        cx.notify();
    }

    fn command_terminal(&self, mut area: Div, cx: &mut Context<Self>) -> Div {
        let setup = &self.navigation.setup;
        let Some(run) = setup.terminal.as_ref().filter(|run| {
            self.selected.as_ref().is_some_and(|s| {
                s.project_id == run.owner.project_id
                    && s.task_id.as_ref()
                        == run
                            .owner
                            .task_id
                            .as_ref()
                            .or_else(|| run.created_task.get())
            }) && self.selected == self.saved.sidebar.active
                && run.generation == self.saved.generation
        }) else {
            return area;
        };
        let mut log = div()
            .id("ordinary.terminal.scroll")
            .role(Role::Group)
            .aria_label("Filtered command output")
            .flex()
            .flex_col()
            .min_w_0()
            .max_h(px(200.))
            .overflow_scroll()
            .font_family("Consolas");
        // Freeze the rendered, filtered rows, never the process or its pipe reader.
        // Frozen state is UI-owned. A busy or poisoned lock must never
        // be interpreted as permission to show live output or enable input.
        let Ok(frozen_slot) = run.frozen.try_lock() else {
            return area.child("Terminal review is busy or unavailable. Try again.");
        };
        let frozen = frozen_slot.clone();
        drop(frozen_slot);
        let displayed = frozen.clone().or_else(|| run.snapshots.try_lock().ok().map(|s| Arc::new(s.clone())));
        let scoped_step = frozen.as_ref().and_then(|rows| setup.terminal_find.as_ref()
            .filter(|find| Arc::ptr_eq(&find.view, rows)).and_then(|find| find.scope));
        if let Some(rows) = &displayed {
            if frozen.is_some() && rows.len() > 1 && scoped_step.is_none() {
                area = area.child("Select a step to page through its earlier retained output. Search covers all retained steps.");
            }
            if rows.is_empty() {
                log = log.child("No complete lines received.");
            }
            for (step, text) in rows.iter().enumerate().rev() {
                if scoped_step.is_some_and(|selected| selected != step) { continue; }
                // Live rendering remains small; the frozen search and explicit
                // copy review use the full already-filtered retained snapshot.
                let review = setup.terminal_find.as_ref().filter(|find|
                    frozen.is_some() && Arc::ptr_eq(&find.view, rows)
                        && (rows.len() == 1 || find.scope == Some(step)));
                let visible = if let Some(find) = review {
                    let pages = frozen_output_pages(text);
                    let page = find.page_from_end.min(pages.len() - 1);
                    if pages.len() > 1 {
                        area = area.child(format!("Frozen step {} · Page {} of {}", step + 1, pages.len() - page, pages.len()));
                        for (id, label, target) in [
                            ("older", "Older output", (page + 1 < pages.len()).then_some(page + 1)),
                            ("newer", "Newer output", page.checked_sub(1)),
                            ("latest", "Latest frozen page", (page != 0).then_some(0)),
                        ] {
                            let owner = run.clone();
                            let snapshot = rows.clone();
                            let scope = find.scope;
                            area = area.child(Button::new(format!("ordinary.terminal.page.{id}")).label(label)
                                .on_activate(target.is_none(), cx.listener(move |view, _, w, cx| {
                                    let Some(target) = target else {return;};
                                    if !view.owns_terminal_find(&owner, &snapshot, w) {return;}
                                    let Some(find) = &mut view.navigation.setup.terminal_find else {return;};
                                    if find.scope != scope || find.page_from_end != page
                                        || !terminal_search_navigation_allowed(shortcuts::native_composition(),
                                            find.input.update(cx, |input, cx| input.marked_text_range(w,cx).is_some())) {return;}
                                    find.page_from_end = target;
                                    cx.notify();
                                })));
                        }
                    }
                    pages[page].to_owned()
                } else { terminal_render_tail(text) };
                let notice = if frozen.is_some() && retained_output_has_omission(text) {
                    "\n[Earlier-output omission marker present in retained snapshot.]"
                } else { "" };
                let display = format!("> {} · step {}{}\n{}", run.names[step], step + 1, notice, visible);
                log = log.child(
                    div()
                        .id(("ordinary.terminal.output", step))
                        .role(Role::Label)
                        .aria_value(display.clone())
                        .flex_none()
                        .child(display),
                );
            }
        }
        let running = setup.cancel.is_some();
        let target = run.clone();
        let warning = if run.input.is_some() {
            "Interactive · Live view shows the last 80 lines or 8 KiB; frozen search covers up to 512 lines or 64 KiB. The command may echo or store replies. Never enter secrets. MuseBench omits this transcript from saved logs."
        } else {
            "Filtered output · Live view shows the last 80 lines or 8 KiB per step; frozen search covers up to 512 lines or 64 KiB per step. Filtering can miss secrets. Saved check logs retain original output."
        };
        area = area.child(format!("Managed terminal · {} · revision {}", run.operation, run.revision))
            .child(div().id("ordinary.terminal.warning").role(Role::Label).aria_value(warning).child(warning))
            .child(log);
        if run.input.is_some() {
            let owner = run.clone();
            if let Some(view) = frozen {
                area = self.terminal_find_controls(area, run, &view, cx);
                let original=view.clone();
                area = area.child("Interactive output frozen for temporary review. Page through the retained filtered output or search for a match. The command keeps running and input is paused. Only a selected filtered match can be copied. This view is not exported or saved.")
                    .child(Button::new("ordinary.terminal.interactive.resume").label("Show latest output")
                        .on_activate(false, cx.listener(move |v, _, w, cx| {
                            if !v.owns_terminal_snapshot(&owner, w) { return; }
                            if v.navigation.setup.terminal_find.as_ref().is_some_and(|f| Arc::ptr_eq(&f.view,&original)) {
                                v.navigation.setup.terminal_find=None; cx.notify();
                            }
                        })));
            } else if let Some(rows) = displayed.filter(|r| r.iter().any(|line| !line.is_empty())) {
                area = area.child(Button::new("ordinary.terminal.interactive.freeze").label("Freeze interactive output for review")
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if !v.owns_terminal_snapshot(&owner,w) || shortcuts::native_composition() { return; }
                        if let Some(field)=v.navigation.setup.stdin_field.as_ref() {
                            if field.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) { return; }
                        }
                        if let Ok(mut slot)=owner.frozen.try_lock() {
                            if slot.is_some() { return; } *slot=Some(rows.clone());
                        } else { return; }
                        v.navigation.setup.paste_review=None;
                        v.start_terminal_find(owner.clone(),rows.clone(),w,cx);
                    })));
            }
        } else {
            let owner = run.clone();
            if let Some(view) = frozen {
                area = self.terminal_find_controls(area, run, &view, cx);
                area = self.terminal_export_controls(area, run, &view, scoped_step, cx);
                let resume = owner.clone();
                let original = view.clone();
                area = area.child("Output frozen · Choose a step to page through older output. Search and copy use the bounded retained output. This view does not stop the command. Check for private information before copying.")
                    .child(div().flex().gap_2()
                        .child(Button::new("ordinary.terminal.resume").label("Show latest output")
                            .on_activate(false, cx.listener(move |v, _, w, cx| {
                                if !v.owns_terminal_snapshot(&resume, w) { return; }
                                if let Ok(mut slot) = resume.frozen.try_lock() {
                                    if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &original)) {
                                        *slot = None;
                                        v.navigation.setup.terminal_find = None;
                                        cx.notify();
                                    }
                                }
                            })))
                        .child(Button::new("ordinary.terminal.copy").label(if scoped_step.is_some() { "Copy selected frozen step" } else { "Copy frozen output" })
                            .on_activate(false, cx.listener(move |v, _, w, cx| {
                                if !v.owns_terminal_find(&owner, &view, w) || shortcuts::native_composition()
                                    || v.navigation.setup.terminal_find.as_ref().is_none_or(|find| find.scope != scoped_step) { return; }
                                let Some(text) = owner.frozen.try_lock().ok().and_then(|s|
                                    reviewed_terminal_scope_text(s.as_ref(), &view, &owner.names, scoped_step)) else { return; };
                                v.status = if super::feedback::copy_report(text, cx) {
                                    "Frozen command output copied."
                                } else {
                                    "Clipboard unavailable. Try copying again."
                                }.into();
                                cx.notify();
                            }))));
            } else if let Some(rows) = displayed.filter(|r| r.iter().any(|line| !line.is_empty())) {
                area = area.child(Button::new("ordinary.terminal.freeze").label("Freeze output for review")
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if !v.owns_terminal_snapshot(&owner, w) { return; }
                        if let Ok(mut slot) = owner.frozen.try_lock() {
                            if slot.is_some() { return; }
                            *slot = Some(rows.clone());
                        } else { return; }
                        v.start_terminal_find(owner.clone(), rows.clone(), w, cx);
                    })));
            }
        }
        area = self.terminal_input_controls(area, run, cx)
            .child(Button::new("ordinary.terminal.close").label(if running { "Stop and close terminal" } else { "Close terminal" })
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    let state = &mut v.navigation.setup;
                    if !state.terminal.as_ref().is_some_and(|r| Arc::ptr_eq(r, &target)) { return; }
                    if state.cancel.is_some() {
                        state.stop_command();
                        v.status = "Stopping the command and waiting for cleanup…".into();
                    }
                    state.stdin_field = None;
                    state.terminal_find = None;
                    state.terminal = None;
                    cx.notify();
                })));
        area
    }
}

fn terminal_paste_binding(key: &Keystroke) -> bool {
    key.key == "v" && key.modifiers.control && !key.modifiers.shift
        && !key.modifiers.alt && !key.modifiers.platform && !key.modifiers.function
}

fn terminal_submit_key(event: &KeyDownEvent) -> bool {
    let key = &event.keystroke;
    key.key == "enter" && key.modifiers.control && !key.modifiers.shift
        && !key.modifiers.alt && !key.modifiers.platform && !event.prefer_character_input
}

fn reviewed_terminal_scope_text(current: Option<&Arc<Vec<String>>>, view: &Arc<Vec<String>>, names: &[String], scope: Option<usize>) -> Option<String> {
    if let Some(step) = scope {
        if !Arc::ptr_eq(current?, view) { return None; }
        return Some(format!("> {} · step {}\n{}", names.get(step)?, step + 1, view.get(step)?));
    }
    reviewed_terminal_text(current, view, names)
}

fn reviewed_terminal_text(
    current: Option<&Arc<Vec<String>>>, view: &Arc<Vec<String>>, names: &[String],
) -> Option<String> {
    if !Arc::ptr_eq(current?, view) || view.is_empty() || view.len() > names.len() {
        return None;
    }
    Some(view.iter().enumerate().rev().map(|(i, text)|
        format!("> {} · step {}\n{}", names[i], i + 1, text)).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod managed_terminal_tests {
    #[::core::prelude::v1::test]
    fn frozen_output_paging_preserves_filtered_lines_and_separators() {
        let long = format!("{}\n\n{}\n", "code 🍂\n".repeat(160), "x".repeat(1000));
        for text in ["", "\n", &long, &("ä".repeat(490) + "\n").repeat(100)] {
            let mut pages = frozen_output_pages(text);
            assert!(pages.iter().all(|part| part.len() <= 8192 && part.split('\n').count() <= 80));
            pages.reverse();
            assert_eq!(pages.join("\n"), text);
        }
    }

    #[::core::prelude::v1::test]
    fn invisible_unicode_format_controls_are_withheld() {
        for control in ['\u{00ad}', '\u{034f}', '\u{180e}'] {
            assert_eq!(terminal_line(&format!("prefix{control}suffix")), HIDDEN_LINE);
        }
    }
    #[::core::prelude::v1::test]
    fn filtered_scrollback_searches_older_lines_and_keeps_live_render_bounded() {
        let text = format!("old diagnostic\nsecret=hidden\n{}", "ordinary\n".repeat(110));
        let retained = terminal_projection(&text, true, SCROLLBACK_LINES, SCROLLBACK_BYTES);
        assert!(!retained.contains("secret=hidden"));
        assert!(retained.contains(HIDDEN_LINE));
        let rows = vec![retained.clone()];
        let found = terminal_matches(&rows, "old diagnostic", None, false);
        assert_eq!(found.len(), 1);
        assert_eq!(terminal_match_context(&rows, found[0]).unwrap(), "old diagnostic\n[line hidden]");
        let live = terminal_render_tail(&retained);
        assert!(!live.contains("old diagnostic"));
        assert!(live.starts_with("[earlier output omitted]"));
        assert!(live.len() <= 8192);
        let overflow = terminal_projection(&"safe\n".repeat(SCROLLBACK_LINES + 2), true, SCROLLBACK_LINES, SCROLLBACK_BYTES);
        assert_eq!(overflow.lines().count(), SCROLLBACK_ROWS);
        assert!(overflow.starts_with("[earlier output omitted]"));
        assert!(retained_output_has_omission(&overflow));
        assert!(!retained_output_has_omission(&retained));
        assert!(!retained_output_has_omission("newer\n[earlier output omitted]"));
        let partial = interactive_projection("done\nprivate unfinished", false, SCROLLBACK_LINES, SCROLLBACK_BYTES);
        assert!(!partial.contains("private unfinished"));
    }

    #[::core::prelude::v1::test]
    fn source_line_navigation_stays_positive_and_bounded() {
        assert_eq!(adjacent_source_line(1,false),None);
        assert_eq!(adjacent_source_line(1,true),Some(2));
        assert_eq!(adjacent_source_line(2,false),Some(1));
        assert_eq!(adjacent_source_line(9_999_999,true),None);
        assert_eq!(adjacent_source_line(usize::MAX,true),None);
        assert_eq!(adjacent_source_line(usize::MAX,false),None);
        assert_eq!(adjacent_source_line(0,true),None);
    }

    #[::core::prelude::v1::test]
    fn context_copy_stays_in_filtered_step_and_bounds() {
        let view = vec!["before\nmatch Ω\n[line hidden]\nafter".to_owned(), "other step".to_owned()];
        let target = TerminalMatch { step: 0, line: 1, occurrence: 0 };
        assert_eq!(terminal_match_context(&view, target).as_deref(), Some("before\nmatch Ω\n[line hidden]"));
        assert_eq!(terminal_match_context(&view, TerminalMatch { line: 0, ..target }).as_deref(), Some("before\nmatch Ω"));
        assert_eq!(terminal_match_context(&view, TerminalMatch { line: 3, ..target }).as_deref(), Some("[line hidden]\nafter"));
        assert!(terminal_match_context(&view, TerminalMatch { line: SCROLLBACK_ROWS, ..target }).is_none());
        assert!(terminal_match_context(&vec!["x".repeat(24 * 1024 + 1)], TerminalMatch { line: 0, ..target }).is_none());
    }
    #[::core::prelude::v1::test]
    fn interactive_frozen_output_never_grants_bulk_copy() {
        assert!(!terminal_copy_allowed(true));
        assert!(terminal_copy_allowed(false));
        assert!(terminal_input_unfrozen(Some(false)));
        assert!(!terminal_input_unfrozen(Some(true)));
        assert!(!terminal_input_unfrozen(None));
    }
    #[::core::prelude::v1::test]
    fn terminal_input_actions_do_not_cross_paste_review_or_owner() {
        assert!(terminal_input_action_allowed(true, false, false));
        assert!(!terminal_input_action_allowed(true, true, false));
        assert!(!terminal_input_action_allowed(false, false, false));
        assert!(!terminal_input_action_allowed(true, false, true));
    }
    #[::core::prelude::v1::test]
    fn terminal_search_navigation_rejects_both_composition_signals() {
        assert!(terminal_search_navigation_allowed(false,false));
        assert!(!terminal_search_navigation_allowed(true,false));
        assert!(!terminal_search_navigation_allowed(false,true));
        assert!(!terminal_search_navigation_allowed(true,true));
    }
    #[::core::prelude::v1::test]
    fn terminal_first_and_last_match_targets_are_bounded() {
        assert_eq!(terminal_edge_match(0,false),None);
        assert_eq!(terminal_edge_match(0,true),None);
        assert_eq!(terminal_edge_match(1,false),Some(0));
        assert_eq!(terminal_edge_match(1,true),Some(0));
        assert_eq!(terminal_edge_match(4096,false),Some(0));
        assert_eq!(terminal_edge_match(4096,true),Some(4095));
    }
    #[::core::prelude::v1::test]
    fn terminal_search_case_scope_hidden_and_wrap() {
        let rows=vec!["Alpha\nalpha\n[line hidden] Alpha".to_string(), "ALPHA".to_string()];
        assert_eq!(terminal_matches(&rows,"alpha",None,false).len(),3);
        assert_eq!(terminal_matches(&rows,"alpha",None,true).len(),1);
        assert_eq!(terminal_matches(&rows,"Alpha",Some(0),true).len(),1);
        assert!(terminal_matches(&rows,"",None,false).is_empty());
        assert_eq!(terminal_next_match(0,3,true),Some(2));
        assert_eq!(terminal_next_match(2,3,false),Some(0));
        assert_eq!(terminal_next_match(0,0,false),None);
    }

    #[::core::prelude::v1::test]
    fn repeated_occurrences_are_bounded_and_distinct() {
        let rows=vec!["Ab ab AB".to_string()];
        let found=terminal_matches(&rows,"ab",None,false);
        assert_eq!(found.len(),3);
        assert_eq!(found.iter().map(|m|m.occurrence).collect::<Vec<_>>(),vec![0,1,2]);
        assert_eq!(terminal_matches(&rows,"Ab",None,true).len(),1);
        assert_eq!(terminal_matches(&["x".repeat(MAX_TERMINAL_MATCHES+10)],"x",None,true).len(),MAX_TERMINAL_MATCHES);
        let (exact,limited)=terminal_match_page(&["x".repeat(MAX_TERMINAL_MATCHES)],"x",None,true);
        assert_eq!(exact.len(),MAX_TERMINAL_MATCHES); assert!(!limited);
        let (capped,limited)=terminal_match_page(&["x".repeat(MAX_TERMINAL_MATCHES+1)],"x",None,true);
        assert_eq!(capped.len(),MAX_TERMINAL_MATCHES); assert!(limited);
        let (across,limited)=terminal_match_page(&["x".to_owned(),"x".repeat(MAX_TERMINAL_MATCHES)],"x",None,true);
        assert_eq!(across.len(),MAX_TERMINAL_MATCHES); assert!(limited);
    }

    #[::core::prelude::v1::test]
    fn queued_keyboard_result_must_still_match_snapshot_and_position() {
        let view=vec!["alpha alpha\nbeta".to_owned()];
        let expected=TerminalMatch {step:0,line:0,occurrence:1};
        assert!(terminal_keyboard_match_current(&view,"alpha",None,false,1,expected));
        assert!(!terminal_keyboard_match_current(&view,"alpha",None,false,0,expected));
        assert!(!terminal_keyboard_match_current(&view,"beta",None,false,1,expected));
        assert!(!terminal_keyboard_match_current(&view,"ALPHA",None,true,1,expected));
        assert!(!terminal_keyboard_match_current(&view,"alpha",Some(1),false,1,expected));
        assert!(!terminal_keyboard_match_current(&["changed".to_owned()],"alpha",None,false,1,expected));
    }

    #[::core::prelude::v1::test]
    fn queued_search_buttons_require_the_rendered_state() {
        assert!(terminal_search_state_current("a", Some(0), false, 1, "a", Some(0), false, 1));
        assert!(!terminal_search_state_current("a", Some(0), false, 1, "b", Some(0), false, 1));
        assert!(!terminal_search_state_current("a", Some(0), false, 1, "a", None, false, 1));
        assert!(!terminal_search_state_current("a", Some(0), false, 1, "a", Some(0), true, 1));
        assert!(!terminal_search_state_current("a", Some(0), false, 1, "a", Some(0), false, 0));
    }

    #[::core::prelude::v1::test]
    fn f3_accepts_only_unmodified_or_shift_and_nonrepeating_keys() {
        let mut e=KeyDownEvent { keystroke: gpui_kit::Keystroke { key:"f3".into(), ..Default::default() }, is_held:false, prefer_character_input:false };
        assert_eq!(terminal_f3_direction(&e),Some(false));
        e.keystroke.modifiers.shift=true; assert_eq!(terminal_f3_direction(&e),Some(true));
        e.keystroke.modifiers.control=true; assert_eq!(terminal_f3_direction(&e),None);
        e.keystroke.modifiers.control=false; e.is_held=true; assert_eq!(terminal_f3_direction(&e),None);
        e.is_held=false; e.prefer_character_input=true; assert_eq!(terminal_f3_direction(&e),None);
        e.prefer_character_input=false; e.keystroke.key="f4".into(); assert_eq!(terminal_f3_direction(&e),None);
    }

    #[::core::prelude::v1::test]
    fn interactive_match_context_keeps_filtered_lines_and_view_bounds() {
        let view=vec!["before\n[line hidden]\nmatch Ω\nafter".to_owned(), "other step".into()];
        let target=TerminalMatch { step:0, line:2, occurrence:0 };
        assert_eq!(terminal_numbered_context(&view,target).as_deref(),
            Some("  2 · [line hidden]\n> 3 · match Ω\n  4 · after"));
        assert!(terminal_numbered_context(&view,TerminalMatch {step:1,line:2,occurrence:0}).is_none());
        assert!(terminal_numbered_context(&view,TerminalMatch {step:0,line:SCROLLBACK_ROWS,occurrence:0}).is_none());
        let huge=vec!["x".repeat(24*1024+1)];
        assert!(terminal_numbered_context(&huge,TerminalMatch {step:0,line:0,occurrence:0}).is_none());
    }
    #[::core::prelude::v1::test]
    fn interactive_exact_copy_uses_only_current_visible_match() {
        let view=vec!["first Ω omega\n[line hidden]\nsecond Ω".to_owned()];
        let matches=terminal_matches(&view,"Ω",None,true);
        assert_eq!(matches.len(),2);
        assert!(terminal_keyboard_match_current(&view,"Ω",None,true,1,matches[1]));
        assert!(!terminal_keyboard_match_current(&view,"Ω",None,true,0,matches[1]));
        assert!(terminal_matches(&view,"line hidden",None,false).is_empty());
        let line=view[0].lines().nth(matches[1].line).unwrap();
        assert_eq!(terminal_exact_match(line,"Ω",true,matches[1].occurrence),Some("Ω"));
    }
    #[::core::prelude::v1::test]
    fn exact_copy_uses_original_unicode_and_occurrence_boundaries() {
        assert_eq!(terminal_exact_match("Ab ab AB","ab",false,1),Some("ab"));
        assert_eq!(terminal_exact_match("Ab ab AB","ab",false,2),Some("AB"));
        assert_eq!(terminal_exact_match("Ab ab","ab",true,0),Some("ab"));
        assert_eq!(terminal_exact_match("İ","i",false,0),None);
        assert_eq!(terminal_exact_match("before\nafter","after",true,0),Some("after"));
        assert_eq!(terminal_exact_match("x","",false,0),None);
    }

    #[::core::prelude::v1::test]
    fn search_and_exact_copy_share_unicode_boundaries() {
        let view=vec!["İ i ΟΣ ος".to_owned()];
        let simple=terminal_matches(&view,"i",None,false);
        assert_eq!(simple.len(),1);
        assert_eq!(terminal_exact_match(&view[0],"i",false,simple[0].occurrence),Some("i"));
        let expanded=terminal_matches(&view,"i\u{307}",None,false);
        assert_eq!(expanded.len(),1);
        assert_eq!(terminal_exact_match(&view[0],"i\u{307}",false,expanded[0].occurrence),Some("İ"));
        let greek=terminal_matches(&view,"ος",None,false);
        assert_eq!(greek.len(),2);
        assert_eq!(terminal_exact_match(&view[0],"ος",false,greek[0].occurrence),Some("ΟΣ"));
        assert_eq!(terminal_exact_match(&view[0],"ος",false,greek[1].occurrence),Some("ος"));
    }

    #[::core::prelude::v1::test]
    fn clipboard_draft_lines_are_bounded_and_control_free() {
        assert!(terminal_paste_line_valid("hello"));
        assert!(!terminal_paste_line_valid("one\ntwo"));
        assert!(!terminal_paste_line_valid("a\x1b"));
        assert!(!terminal_paste_line_valid(&"x".repeat(1025)));
    }

    #[::core::prelude::v1::test]
    fn frozen_terminal_requires_that_exact_filtered_view() {
        let names = vec!["build".into(), "check".into()];
        let view = Arc::new(vec![terminal_tail("API_KEY=hidden", true), "done".into()]);
        assert_eq!(reviewed_terminal_text(Some(&view), &view, &names).unwrap(),
            "> check · step 2\ndone\n> build · step 1\n[line hidden]");
        let later = Arc::new((*view).clone());
        assert!(reviewed_terminal_text(Some(&later), &view, &names).is_none());
        assert!(reviewed_terminal_text(None, &view, &names).is_none());
    }
    use super::*;
    #[::core::prelude::v1::test]
    fn command_requires_exact_unique_reviewable_declaration() {
        let scripts = [
            ("test", "node test.js", true),
            ("other", "node test.js", true),
            ("shell", "npm run foo", false),
        ];
        for bad in [
            "test && run",
            "shell",
            "node test.js",
            "file:///test",
            "test\n",
        ] {
            assert_eq!(matching_script(scripts.into_iter(), bad), None);
        }
        assert_eq!(matching_script(scripts.into_iter(), "test"), Some("test"));
        assert_eq!(
            matching_script(scripts[..1].iter().copied(), "node test.js"),
            Some("test")
        );
    }
    #[::core::prelude::v1::test]
    fn terminal_normalizes_styles_before_redaction_and_diagnostic_lookup() {
        let body = terminal_tail("\x1b[31msrc/lib.rs:42:2\x1b[0m\napi_\x1b[32mkey=sample\npending", false);
        assert_eq!(body, "src/lib.rs:42:2\n[line hidden]");
        assert_eq!(output_locations::locations(&body, true, true, |p| p == "src/lib.rs")[0].line, 42);
        assert!(!terminal_tail("-----BE\x1b[0mGIN PRIVATE KEY-----\nshort", true).contains("short"));
        assert!(!terminal_tail("\x1b]0;hidden\nshort", true).contains("short"));
        assert_eq!(interactive_tail("\x1b[33mProceed [Y/n]\x1b[0m", false), "[Possible yes/no prompt · Y/n]");
    }
    #[::core::prelude::v1::test]
    fn terminal_holds_partial_lines_and_filters_credentials_and_controls() {
        assert_eq!(terminal_tail("ready\npartial", false), "ready");
        assert_eq!(terminal_tail("ready\npartial", true), "ready\npartial");
        assert_eq!(terminal_tail("step 1\rstep 2\rcomplete\n", true), "complete");
        assert_eq!(terminal_tail("Downloading 100%\r\x1b[2KDone\n", true), "Done");
        assert_eq!(terminal_tail("step 100\rstep 2\x1b[K\n", true), "step 2");
        assert_eq!(terminal_tail("api_\r\x1b[2Kkey=bad\n", true), HIDDEN_LINE);
        assert_eq!(terminal_tail("-----BE\r\x1b[2KGIN KEY-----\nnext\n", true), "[output hidden · possible key material]");
        assert_eq!(terminal_tail("safe\r\x1b[1Kbad\n", true), "[output hidden · unsupported terminal controls]");
        assert_eq!(terminal_tail("api_\rkey=bad\rcomplete\n", true), HIDDEN_LINE);
        assert!(!terminal_tail("-----BE\rGIN PRIVATE KEY-----\nshort", true).contains("short"));
        let label = "MUSEBENCH_TIMEOUT_FIXTURE_STARTED";
        assert_eq!(terminal_tail(label, true), label);
        for hidden in [
            "API_KEY=value",
            "Authorization: Bearer sample",
            "https://example.test",
            "a\u{202e}b",
            "\x1b]8;;file://x",
            "password: test",
            "sk-short",
            "session_id=sample",
        ] {
            assert_eq!(terminal_line(hidden), HIDDEN_LINE);
        }
        assert!(!terminal_tail("-----BEGIN PRIVATE KEY-----\nshort", true).contains("short"));
    }
    #[::core::prelude::v1::test]
    fn incomplete_interactive_prompts_show_only_fixed_hints() {
        assert_eq!(interactive_tail("ready\nProceed [y/N] ", false),
            "ready\n[Possible yes/no prompt · y/N]");
        for tail in ["example:", "example?", "example>", "example [Y/n]", "example", "example (y/N)"] {
            let value = interactive_tail(tail, false);
            assert!(value.contains("prompt") || value.contains("Partial output hidden"));
            assert!(!value.contains("example"));
        }
        assert_eq!(interactive_tail("done\n", false), "done");
        assert_eq!(interactive_tail("done", true), "done");
    }

    #[::core::prelude::v1::test]
    fn terminal_keeps_only_recent_bounded_lines() {
        let output = terminal_tail(&format!("old\n{}new", "hello world\n".repeat(900)), true);
        assert!(output.ends_with("new") && !output.contains("old"));
        assert_eq!(output.lines().count(), 81);
        assert!(
            terminal_tail(&format!("{}\n", "abcd ".repeat(200)).repeat(100), true).len() <= 8192
        );
    }
}


#[cfg(test)]
mod terminal_nonblocking_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn busy_terminal_state_fails_closed_without_waiting() {
        let frozen = std::sync::Mutex::new(None::<Arc<Vec<String>>>);
        let held = frozen.lock().unwrap();
        assert!(!terminal_input_unfrozen(frozen.try_lock().ok().map(|slot| slot.is_some())));
        drop(held);
        assert!(terminal_input_unfrozen(frozen.try_lock().ok().map(|slot| slot.is_some())));
        let held = frozen.lock().unwrap();
        assert!(frozen.try_lock().is_err());
        drop(held);
    }
}
