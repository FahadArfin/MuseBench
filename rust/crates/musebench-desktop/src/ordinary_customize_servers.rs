//! CLI profile MCP configuration only. Neither inspection nor review contacts
//! an endpoint, starts a local server or changes provider credentials.
use super::*;
use gpui_kit::component::{
    input::{Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{ServerAction, ServerDraft, ServerReview, ServerRow};

#[path = "ordinary_customize_server_jobs.rs"]
mod jobs;
#[path = "ordinary_customize_server_auth.rs"] mod auth;
#[path = "ordinary_customize_server_view.rs"]
mod view;
#[path = "ordinary_customize_server_recipes.rs"]
mod recipes;

pub(super) fn has_recipe(entry: &Entry) -> bool {
    recipes::Recipe::resolve(entry).is_some_and(|recipe| recipe.draft().is_ok())
}

const PAGE: usize = 10;

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    selection: Option<Selection>,
    root: Option<String>,
    generation: String,
}
impl Binding {
    fn current(v: &OrdinaryStartupView) -> Option<Self> {
        if v.closing
            || v.opening
            || v.section != Section::Appearance
            || v.customize.shown_tab() != Some("mcp")
            || v.selected != v.saved.sidebar.active
        {
            return None;
        }
        Some(Self {
            selection: v.selected.clone(),
            root: v.saved.sidebar.active_project_root.clone(),
            generation: v.saved.generation.clone(),
        })
    }
}

#[derive(Default)]
pub(super) struct Pane {
    binding: Option<Binding>,
    review: Option<ServerReview>,
    selected: Option<usize>,
    offset: usize,
    form: Option<Form>,
    recipe: Option<&'static recipes::Recipe>,
    request: Option<ServerAction>,
    auth: Option<Box<auth::Proposal>>,
    auth_run: Option<auth::Operation>,
    stamp: Arc<()>,
}

impl Pane {
    fn selected(&self) -> Option<&ServerRow> {
        let rows = &self.review.as_ref()?.rows;
        if let Some(original) = self.form.as_ref().and_then(|f| f.editing.as_ref()) {
            // A refreshed draft can survive list reordering, but never a
            // changed entry, approval, or newly conflicting project source.
            return rows.iter().find(|row| *row == original);
        }
        rows.get(self.selected?)
    }

    fn changed(&mut self) {
        self.stamp = Arc::new(());
        self.request = None;
        self.auth = None;
    }

    fn can_add(&self) -> bool {
        self.review.as_ref().is_some_and(|review| review.can_add)
    }

    fn proposal(&self, operation: Edit, cx: &App) -> Result<ServerAction, &'static str> {
        if matches!(operation, Edit::ReplaceDefinition) {
            let form = self.form.as_ref().filter(|f| f.replacing).ok_or("Open the server editor.")?;
            let row = self.selected().filter(|row| Some(*row) == form.editing.as_ref() && editable(row))
                .ok_or("The inspected server changed. Discard this draft and inspect it again.")?;
            let original = row.details.as_ref().ok_or("Inspect the server again.")?;
            let draft = form.draft(cx)?;
            if name_of(&draft) != row.name || std::mem::discriminant(original) != std::mem::discriminant(&draft) {
                return Err("The server name and transport must stay the same.");
            }
            if original.validated().as_ref().ok() == Some(&draft) {
                return Err("Change the endpoint, executable or arguments before reviewing.");
            }
            return Ok(ServerAction::ReplaceDefinition {
                name: row.name.clone(), revision: row.revision.clone(), draft,
            });
        }
        if matches!(operation, Edit::UpdateOptions) {
            let form = self.form.as_ref().filter(|f| !f.replacing).ok_or("Open the options editor.")?;
            let row = self.selected().filter(|r| Some(*r) == form.editing.as_ref() && editable(r))
                .ok_or("The inspected server changed. Discard this draft and inspect the current settings.")?;
            if form.folder.as_ref().is_some_and(|field| !field.read(cx).value().is_empty()) {
                return Err("Apply the project subfolder to the draft or clear the subfolder field before reviewing.");
            }
            let draft = row.details.as_ref().ok_or("Inspect the server again.")?;
            let value = form.options.read(cx).value();
            let raw = if value.trim().is_empty() { "{}" } else { value.trim() };
            let next = self.review.as_ref().ok_or("Inspect the server again.")?
                .review_profile_options(draft, raw)
                .map_err(|_| "Check the JSON, tool names and timeouts. A fixed folder must be inside the selected project.")?;
            if next == row.options && row.required == form.required {
                return Err("Change a setting before reviewing this server.");
            }
            return Ok(ServerAction::UpdateOptions {
                name: row.name.clone(), revision: row.revision.clone(),
                options: raw.to_owned(), required: form.required,
            });
        }
        if matches!(operation, Edit::Add) && self.can_add() {
            if let Some(recipe) = self.recipe {
                if self.form.is_some() || self.review.as_ref().is_some_and(|review| {
                    review.rows.iter().any(|row| row.name.eq_ignore_ascii_case(recipe.name))
                }) {
                    return Err("This server name is already configured. Inspect the existing entry.");
                }
                return Ok(ServerAction::Save(recipe.draft()?));
            }
            let draft = self.form.as_ref().ok_or("Open the server editor.")?.draft(cx)?;
            if self.review.as_ref().is_some_and(|r| {
                r.rows
                    .iter()
                    .any(|row| row.name.eq_ignore_ascii_case(name_of(&draft)))
            }) {
                return Err("Choose a server name that is not already in this profile.");
            }
            let options=self.form.as_ref().ok_or("Open the server editor.")?.options.read(cx).value();
            let options=options.trim();
            if !options.is_empty() && options!="{}" {
                self.review.as_ref().ok_or("Inspect the server list again.")?
                    .review_profile_options(&draft, options)
                    .map_err(|_| "Check the JSON, tool names, timeouts and framing. Only local servers support a fixed folder inside the selected project.")?;
                return Ok(ServerAction::SaveWithOptions(draft,options.to_string()));
            }
            return Ok(ServerAction::Save(draft));
        }
        let row = self.selected().ok_or("Inspect the server again.")?;
        let exact = editable(row);
        let name = row.name.clone();
        match operation {
            Edit::Enable if !row.enabled && exact => Ok(ServerAction::Enable(name)),
            Edit::Disable if row.enabled => Ok(ServerAction::Disable(name)),
            Edit::Approve if !row.approved && exact => Ok(ServerAction::Approve(name)),
            Edit::Remove => Ok(ServerAction::Remove(name)),
            _ => Err("This configuration cannot be approved or enabled here."),
        }
    }
}

fn editable(row: &ServerRow) -> bool {
    row.supported && !row.conflicted && row.options_json.is_some()
        && row.details.as_ref().is_some_and(|draft| name_of(draft) == row.name && displayable(draft))
}

impl Customize {
    pub(in crate::ordinary_startup_view) fn server_edits(&self, cx: &App) -> bool {
        self.servers.request.is_some() || self.servers.recipe.is_some() || self.servers.auth.is_some()
            || self.servers.form.as_ref().is_some_and(|f| f.dirty(cx))
    }
    pub(super) fn reviewing_server_recipe(&self) -> bool { self.servers.recipe.is_some() }
    pub(in crate::ordinary_startup_view) fn server_private(&self) -> bool {
        self.shown_tab() == Some("mcp") && (self.pending || self.servers.binding.is_some())
    }
}

fn name_of(draft: &ServerDraft) -> &str {
    match draft {
        ServerDraft::Https { name, .. } | ServerDraft::Stdio { name, .. } => name,
    }
}

fn displayable(draft: &ServerDraft) -> bool {
    // Do not allow direction marks or control characters to reorder, hide or
    // replace a portion of the address or ordered argument list in a review.
    fn plain(text: &str) -> bool {
        !text.chars().any(|ch| {
            ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
    }
    match draft {
        ServerDraft::Https { name, url } => plain(name) && plain(url),
        ServerDraft::Stdio { name, command, args } => {
            plain(name) && plain(command) && args.iter().all(|arg| plain(arg))
        }
    }
}

struct Form {
    editing: Option<ServerRow>,
    replacing: bool,
    required: bool,
    name: Entity<InputState>,
    address: Entity<InputState>,
    args: Option<Entity<TextareaState>>,
    options: Entity<TextareaState>,
    folder: Option<Entity<InputState>>,
    _watch: Vec<Subscription>,
}

impl Form {
    fn new(local: bool, editing: Option<&ServerRow>, replacing: bool, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let name = cx.new(|cx| {
            InputState::new(w, cx).placeholder("my-tools").validate(|s, _| {
                s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        });
        let address = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(if local {
                    r"C:\path\to\server.exe"
                } else {
                    "https://your-service.example/mcp"
                })
                .validate(move |s, _| {
                    if local {
                        !s.chars().any(char::is_control) && s.encode_utf16().count() <= 4096
                    } else {
                        ServerDraft::accepts_https_input(s)
                    }
                })
        });
        let original = editing.filter(|_| replacing).and_then(|row| row.details.as_ref());
        if let Some(draft) = original {
            let value = match draft {
                ServerDraft::Https { url, .. } => url,
                ServerDraft::Stdio { command, .. } => command,
            };
            address.update(cx, |i, cx| i.set_value(value.clone(), w, cx));
        }
        let mut watch = Vec::new();
        for field in [&name, &address] {
            watch.push(cx.subscribe_in(field, w, |v, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    v.server_form_changed(cx);
                }
            }));
        }
        let args = local.then(|| {
            let input = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .auto_grow(3, 7)
                    .placeholder(r#"["server.mjs"]"#)
            });
            let initial = match original {
                Some(ServerDraft::Stdio { args, .. }) => serde_json::json!(args).to_string(),
                _ => "[]".into(),
            };
            input.update(cx, |i, cx| i.set_value(initial, w, cx));
            watch.push(cx.subscribe_in(&input, w, |v, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    v.server_form_changed(cx);
                }
            }));
            input
        });
        let options = cx.new(|cx| TextareaState::new(w,cx).auto_grow(2,6)
            .placeholder(r#"{"enabled_tools":["list_files"],"tool_timeout_sec":60}"#));
        if let Some(value) = editing.and_then(|row| row.options_json.as_ref()) {
            options.update(cx, |i, cx| i.set_value(value.clone(), w, cx));
        }
        watch.push(cx.subscribe_in(&options,w,|v,_,event,_,cx|{
            if matches!(event,InputEvent::Change) {v.server_form_changed(cx);}
        }));
        let folder = (local && editing.is_some() && !replacing).then(|| {
            let input = cx.new(|cx| InputState::new(w, cx)
                .placeholder(r"tools\server")
                .validate(|s, _| s.encode_utf16().count() <= 4096
                    && !s.chars().any(char::is_control)
                    && !s.contains([':', '@', '$', '%', '?', '#', '=', '*', '"', '<', '>', '|'])));
            watch.push(cx.subscribe_in(&input, w, |v, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { v.server_form_changed(cx); }
            }));
            input
        });
        if replacing {
            address.read(cx).focus_handle(cx).focus(w, cx);
        } else if editing.is_some() {
            options.read(cx).focus_handle(cx).focus(w, cx);
        } else {
            name.read(cx).focus_handle(cx).focus(w, cx);
        }
        Self {
            editing: editing.cloned(),
            replacing,
            required: editing.is_some_and(|row| row.required),
            name,
            address,
            args,
            options,
            folder,
            _watch: watch,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.editing.is_some() || !self.name.read(cx).value().is_empty()
            || !self.address.read(cx).value().is_empty()
            || !self.options.read(cx).value().is_empty()
            || self
                .args
                .as_ref()
                .is_some_and(|a| a.read(cx).value().as_ref() != "[]")
    }

    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        [&self.name, &self.address]
            .iter()
            .any(|i| i.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()))
            || self.options.update(cx, |v, cx| v.marked_text_range(w, cx).is_some())
            || self.folder.as_ref().is_some_and(|i| i.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()))
            || self
                .args
                .as_ref()
                .is_some_and(|i| i.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()))
    }

    fn draft(&self, cx: &App) -> Result<ServerDraft, &'static str> {
        let name = self.editing.as_ref().map(|r| r.name.clone())
            .unwrap_or_else(|| self.name.read(cx).value().to_string());
        if !name.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) {
            return Err("Start the server name with a letter or digit.");
        }
        let address = self.address.read(cx).value().to_string();
        let draft = if let Some(input) = &self.args {
            let source = input.read(cx).value();
            if source.len() > 2 * 1024 * 1024 {
                return Err("The argument list is too large.");
            }
            let args: Vec<String> = serde_json::from_str(source.as_ref())
                .map_err(|_| "Enter a JSON array of strings. Use [] for no arguments.")?;
            if args.len() > 80 || args.iter().any(|s| s.encode_utf16().count() > 4096) {
                return Err("Use at most 80 arguments of up to 4,096 characters each.");
            }
            ServerDraft::Stdio {
                name,
                command: address,
                args,
            }
        } else {
            ServerDraft::Https { name, url: address }
        };
        if !displayable(&draft) {
            return Err("Remove invisible formatting and control characters.");
        }
        let checked = draft.validated().map_err(|_| {
            if self.args.is_some() {
                "Check the name, executable and arguments. Use a program name or absolute local path. Omit secrets, substitutions and inline key=value arguments."
            } else {
                "Check the name and HTTPS address. Omit credentials, query strings, fragments and substitutions."
            }
        })?;
        if !displayable(&checked) {
            return Err("This configuration cannot be fully displayed for review.");
        }
        Ok(checked)
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Add,
    UpdateOptions,
    ReplaceDefinition,
    Approve,
    Enable,
    Disable,
    Remove,
}
impl Edit {
    fn from_action(action: &ServerAction) -> Self {
        match action {
            ServerAction::Save(_) | ServerAction::SaveWithOptions(..) => Self::Add,
            ServerAction::UpdateOptions { .. } => Self::UpdateOptions,
            ServerAction::ReplaceDefinition { .. } => Self::ReplaceDefinition,
            ServerAction::Approve(_) => Self::Approve,
            ServerAction::Enable(_) => Self::Enable,
            ServerAction::Disable(_) => Self::Disable,
            ServerAction::Remove(_) => Self::Remove,
        }
    }
}

#[derive(Clone, Copy)]
enum Control {
    New { local: bool },
    EditOptions,
    EditDefinition,
    ToggleRequired,
    WorkingFolder(bool),
    InspectRecipeConflict,
    Inspect(usize),
    OpenMatch(usize),
    Page(usize),
    Propose(Edit),
    AuthReview(bool),
    Commit,
    Back,
    Discard,
    Refresh,
}

impl OrdinaryStartupView {
    pub(super) fn server_project_visible(&self) -> bool {
        let pane = &self.customize.servers;
        pane.binding.is_some()
            && Binding::current(self) == pane.binding
            && pane.form.is_none()
            && pane.recipe.is_none()
            && pane.request.is_none() && pane.auth.is_none() && pane.auth_run.is_none()
    }

    fn server_form_changed(&mut self, cx: &mut Context<Self>) {
        if self.customize.pending || self.customize.servers.form.is_none() {
            return;
        }
        self.customize.servers.changed();
        self.customize.notice.clear();
        cx.notify();
    }

    fn server_control(&mut self, stamp: &Arc<()>, action: Control, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.customize.project_mcp.active()
            || self.customize.confirm
            || self.customize.servers.auth.is_some() || self.customize.servers.auth_run.is_some()
            || !Arc::ptr_eq(stamp, &self.customize.servers.stamp)
            || self.customize.shown_tab() != Some("mcp")
            || self.section != Section::Appearance
        {
            return;
        }
        if matches!(action, Control::Discard) {
            let pane = &mut self.customize.servers;
            pane.changed();
            pane.form = None;
            pane.recipe = None;
            self.customize.notice.clear();
            cx.notify();
            return;
        }
        let Some(binding) = Binding::current(self) else {
            return;
        };
        if self.customize.servers.binding.as_ref() != Some(&binding) {
            return;
        }
        if shortcuts::native_composition()
            || self
                .customize
                .servers
                .form
                .as_ref()
                .is_some_and(|f| f.composing(w, cx))
        {
            self.customize.notice = "Finish composing text before continuing.".into();
            cx.notify();
            return;
        }
        if matches!(action, Control::Refresh) {
            self.inspect_servers(true, cx);
            return;
        }
        if !self
            .customize
            .owner
            .as_ref()
            .is_some_and(|(target, _)| target == &binding.selection)
        {
            return;
        }
        // A stale action from the unfiltered list must not edit a hidden row.
        if self.customize.servers.form.is_none() && self.customize.servers.recipe.is_none()
            && self.customize.servers.request.is_none()
            && !self.customize.installed_query.read(cx).value().trim().is_empty()
            && !matches!(action, Control::OpenMatch(_))
        {
            return;
        }
        if let Control::AuthReview(login) = action {
            self.begin_configured_mcp_auth(binding, login, w, cx);
            return;
        }
        if matches!(action, Control::Commit) {
            if w.is_visible() && w.is_window_active() {
                self.commit_server(binding, cx);
            } else {
                self.customize.notice = "Return to this window to confirm the change.".into();
                cx.notify();
            }
            return;
        }
        let pane = &mut self.customize.servers;
        let Some(review) = pane.review.as_ref() else {
            return;
        };
        self.customize.notice.clear();
        match action {
            Control::InspectRecipeConflict if pane.request.is_none() => {
                let Some(recipe) = pane.recipe else { return };
                let Some(index) = review.rows.iter().position(|r| r.name.eq_ignore_ascii_case(recipe.name))
                    else { return };
                pane.recipe = None;
                self.customize.installed_query.update(cx, |f, cx| f.set_value("", w, cx));
                pane.selected = Some(index);
                pane.offset = (index / PAGE) * PAGE;
            }
            Control::New { local } if review.can_add && pane.form.is_none() => {
                pane.selected = None;
                pane.form = Some(Form::new(local, None, false, w, cx));
            }
            Control::EditOptions | Control::EditDefinition if pane.form.is_none() && pane.request.is_none() => {
                let Some(row) = pane.selected().filter(|row| editable(row)) else { return };
                let local = matches!(row.details, Some(ServerDraft::Stdio { .. }));
                pane.form = Some(Form::new(local, Some(row), matches!(action, Control::EditDefinition), w, cx));
            }
            Control::ToggleRequired if pane.request.is_none() => {
                let Some(form) = pane.form.as_mut().filter(|f| f.editing.is_some() && !f.replacing) else { return };
                form.required = !form.required;
            }
            Control::WorkingFolder(use_folder) if pane.request.is_none() => {
                let Some(form) = pane.form.as_ref().filter(|f| !f.replacing) else { return };
                let Some(row) = pane.selected().filter(|r| Some(*r) == form.editing.as_ref() && editable(r)) else { return };
                let Some(field) = &form.folder else { return };
                let relative = field.read(cx).value();
                if !use_folder && !relative.is_empty() { return; }
                let value = form.options.read(cx).value();
                let raw = if value.trim().is_empty() { "{}" } else { value.trim() };
                match review.working_folder_options(row, raw, use_folder.then_some(relative.as_ref())) {
                    Ok(next) => {
                        form.options.update(cx, |i, cx| i.set_value(next, w, cx));
                        field.update(cx, |i, cx| i.set_value("", w, cx));
                    }
                    Err(_) => self.customize.notice =
                        "Check the JSON and use a literal project subfolder without drive letters, variables or parent references.".into(),
                }
            }
            Control::OpenMatch(i) if review.rows.get(i).is_some()
                && pane.form.is_none() && pane.recipe.is_none() && pane.request.is_none() => {
                if self.customize.installed_query.update(cx, |f, cx| f.marked_text_range(w, cx).is_some()) {
                    return;
                }
                pane.offset = (i / PAGE) * PAGE;
                pane.selected = Some(i);
                self.customize.installed_query.update(cx, |f, cx| f.set_value("", w, cx));
            }
            Control::Inspect(i) if review.rows.get(i).is_some() => {
                pane.selected = (pane.selected != Some(i)).then_some(i);
            }
            Control::Page(offset) if offset < review.rows.len() => {
                pane.selected = None;
                pane.offset = offset;
            }
            Control::Propose(operation) => {
                let proposal = pane.proposal(operation, cx);
                pane.changed();
                match proposal {
                    Ok(action) => pane.request = Some(action),
                    Err(message) => self.customize.notice = message.into(),
                }
                cx.notify();
                return;
            }
            Control::Back => (),
            _ => return,
        }
        pane.changed();
        cx.notify();
    }
}
