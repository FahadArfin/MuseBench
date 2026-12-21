// Search covers only the app's fixed directory. No query, saved source,
// or tool activity is interpreted as a command or an execution grant.
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    Selectable,
};
use musebench_platform::ordinary_profile::SavedGuidanceField;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Context,
    SourceSearch,
    History,
    Checks,
    Output,
    Checkpoints,
    Worktrees,
    Reviewers,
    Goals,
    Extensions,
    Semantic,
    Dynamic,
    Activity,
    SourceReview,
}

struct Entry {
    target: Destination,
    title: &'static str,
    summary: &'static str,
    input: &'static str,
    result: &'static str,
}

const TOOLS: &[Entry] = &[
    Entry {
        target: Destination::Context,
        title: "Source context",
        summary: "Review project instructions and workspace guidance.",
        input: "The selected project and its saved guidance.",
        result: "Inspect the current text before editing. Saving requires a separate action.",
    },
    Entry {
        target: Destination::SourceSearch,
        title: "Workspace source search",
        summary: "Find literal text or whole identifiers in the selected chat’s project files.",
        input: "Search text or an identifier in the current workspace.",
        result: "Matches use the text as written. Identical names can refer to different symbols because this search doesn’t resolve TypeScript types.",
    },
    Entry {
        target: Destination::History,
        title: "History search",
        summary: "Find retained conversations and original message excerpts.",
        input: "Search text, project scope and whether to include archived chats.",
        result: "Matching chats and excerpts from the retained history. Open a result to inspect the original.",
    },
    Entry {
        target: Destination::Checks,
        title: "Validation diagnostics",
        summary: "Review project checks, validation order and file or line diagnostics.",
        input: "Package scripts and a saved validation profile for the current source revision.",
        result: "Review supported checks before running them under your local account. Results apply to the checked revision.",
    },
    Entry {
        target: Destination::Output,
        title: "Captured output",
        summary: "Browse and search saved command logs.",
        input: "A capture in this chat, a page or an exact search query.",
        result: "Bounded output pages show capture limits and expiry. Opening a log never reruns the command.",
    },
    Entry {
        target: Destination::Checkpoints,
        title: "Restore and redo",
        summary: "Compare files with a saved checkpoint before restoring anything.",
        input: "Checkpoint, reviewed revision and selected text files.",
        result: "Review conflicts and the pre-restore checkpoint. Writers must be idle before restoring files.",
    },
    Entry {
        target: Destination::Worktrees,
        title: "Worktrees",
        summary: "Review isolated Git checkouts for this project.",
        input: "Project, branch and base revision.",
        result: "Inspect the managed checkout list. Creating or recovering a checkout needs a separate review.",
    },
    Entry {
        target: Destination::Reviewers,
        title: "Independent reviewers",
        summary: "Find the reviewer controls under Muse connection.",
        input: "A focused review request for the current Muse chat and a compatible checkout.",
        result: "Review the request before starting a reviewer. Bringing its findings into your draft is a separate action.",
    },
    Entry {
        target: Destination::Goals,
        title: "Goal continuation",
        summary: "Review the chat’s saved objective and continuation limits.",
        input: "A chat goal, validation profile and round and time budgets.",
        result: "Open the goal editor. Editing the goal does not start a run.",
    },
    Entry {
        target: Destination::Extensions,
        title: "Reviewed extensions",
        summary: "Inspect MCP servers, skills, hooks and plugins in Customize.",
        input: "A saved extension or server definition.",
        result: "Inspect configuration and permissions before activation. Connection availability is checked separately.",
    },
    Entry {
        target: Destination::Semantic,
        title: "Code navigation",
        summary: "Find JavaScript and TypeScript definitions, references, possible implementations and declaration details.",
        input: "Search a name and choose a matching project file, line and column.",
        result: "Follow local imports and re-exports in eligible files. The viewer does not run a TypeScript compiler or resolve every scope.",
    },
    Entry {
        target: Destination::Dynamic,
        title: "Dynamic model-tool loading",
        summary: "Attach native tool schemas to a live model on demand.",
        input: "A supported native extension and discovery protocol.",
        result: "Inspect the built-in workspace gateway catalog below. This is not a connected model inventory; search never registers native model tools.",
    },
    Entry {
        target: Destination::Activity,
        title: "Tool activity",
        summary: "Inspect saved tool and agent activity for this chat.",
        input: "The selected chat and the retained run history.",
        result: "Review recorded requests, outcomes and available output. Truncated entries are marked.",
    },
    Entry {
        target: Destination::SourceReview,
        title: "On-demand source review",
        summary: "Check disabled profile MCP servers for this project.",
        input: "Saved definitions, local reviews and project or plugin name conflicts.",
        result: "Inspect issues or verify a local executable’s SHA-256. This review never starts a server or gives the model access.",
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolPage {
    Directory,
    Navigation,
    Analysis,
}

// The first four operations form navigation-v1. The complete list describes
// analysis-v1. Browsing either list does not configure an MSP connection.
type Operation = (&'static str, &'static str, &'static str);
const OPERATIONS: &[Operation] = &[
    ("definition", "Follow a selected name to its declaration through local imports and re-exports.", "Position"),
    ("references", "Find imports, re-exports and possible uses, including renamed and namespace imports.", "Position"),
    ("implementation", "Find classes that explicitly implement an interface or extend a class. Follows explicit inheritance across scanned files. Structural matches are excluded.", "Position"),
    ("hover", "Show the local declaration, annotations, JSDoc and simple initializer shapes. Full compiler inference is unavailable.", "Position"),
    ("workspace_symbols", "Search named JS/TS declarations by partial name or initials in eligible project files.", "Query up to 100 UTF-16 units"),
    ("document_symbols", "Read a file outline of named symbols and their source positions.", "Source path"),
    ("syntax_diagnostics", "Find parser errors and missing tokens with Tree-sitter. Project type checking and builds are excluded.", "Source path"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceOperation { Definition, References, Implementation, Hover }

impl SourceOperation {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Definition => "Find definition",
            Self::References => "Find references",
            Self::Implementation => "Find implementations",
            Self::Hover => "Show quick info",
        }
    }

    fn named(name: &str) -> Option<Self> {
        match name {
            "definition" => Some(Self::Definition),
            "references" => Some(Self::References),
            "implementation" => Some(Self::Implementation),
            "hover" => Some(Self::Hover),
            _ => None,
        }
    }
}

fn matches_query(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split(musebench_core::work::document::js_whitespace)
        .all(|term| text.contains(term))
}

fn matching_operations(page: ToolPage, query: &str) -> impl Iterator<Item = Operation> + '_ {
    let count = match page {
        ToolPage::Directory => 0,
        ToolPage::Navigation => 4,
        ToolPage::Analysis => OPERATIONS.len(),
    };
    OPERATIONS
        .iter()
        .copied()
        .take(count)
        .filter(move |(name, summary, _)| matches_query(query, &format!("{name} {summary}")))
}

impl Entry {
    fn matches(&self, query: &str) -> bool {
        matches_query(
            query,
            &format!(
                "{} {} {} {}",
                self.title, self.summary, self.input, self.result
            ),
        )
    }

    fn unavailable(&self, view: &OrdinaryStartupView, owner: &Selection) -> Option<&'static str> {
        match self.target {
            Destination::SourceReview if !cfg!(feature = "standalone") => Some("Requires the standalone desktop"),
            Destination::Dynamic => Some("Native support unavailable"),
            Destination::SourceSearch
                if owner.task_id.as_ref().is_none_or(|id| {
                    !view.saved.sidebar.known_tasks().any(|t| {
                        t.id == *id && t.project_id == owner.project_id
                    })
                }) =>
            {
                Some("Open a saved chat first")
            }
            Destination::Reviewers if view.cli_target().as_ref() != Some(owner) => {
                Some("Open an active Muse chat first")
            }
            Destination::Checks
            | Destination::Output
            | Destination::Checkpoints
            | Destination::Activity
            | Destination::Goals
                if owner.task_id.is_none() =>
            {
                Some("Open a chat first")
            }
            Destination::Worktrees if view.navigation.reviewing_navigation() => {
                Some("Finish the open project or chat form first")
            }
            _ => None,
        }
    }
}

struct WorkspaceTools {
    owner: Selection,
    generation: String,
    page: ToolPage,
    expanded: Option<usize>,
    keyboard_selection: Option<usize>,
    query: Entity<InputState>,
    operations_query: Entity<InputState>,
    _watch: [Subscription; 2],
}

impl WorkspaceTools {
    fn input(&self) -> &Entity<InputState> {
        if self.page == ToolPage::Directory {
            &self.query
        } else {
            &self.operations_query
        }
    }
}

// Selection is an index in the fixed directory, never an index in a stale
// filtered result. Disabled entries are absent from the eligible list.
fn workspace_tool_step(eligible: &[usize], current: Option<usize>, backwards: bool) -> Option<usize> {
    if eligible.is_empty() { return None; }
    match current.and_then(|index| eligible.iter().position(|item| *item == index)) {
        Some(position) if backwards => Some(eligible[(position + eligible.len() - 1) % eligible.len()]),
        Some(position) => Some(eligible[(position + 1) % eligible.len()]),
        None if backwards => eligible.last().copied(),
        None => eligible.first().copied(),
    }
}

impl OrdinaryStartupView {
    fn workspace_tools_target(&self) -> Option<Selection> {
        self.selected.clone().filter(|owner| {
            self.section == Section::Code
                && self.saved.sidebar.active.as_ref() == Some(owner)
                && !self.closing
                && !self.opening
                && !self.has_full_view()
                && !self.gallery.open()
                && !self.plan.open()
                && !self.session_browser_open()
                && !self.organizing()
                && !self.project_preview.active()
                && self.document_viewer.is_none()
                && self.feedback.is_none()
        })
    }

    pub(super) fn workspace_tools_open(&self) -> bool {
        self.tool_activity.directory.is_some()
    }

    pub(super) fn focus_workspace_tools(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.tool_activity.directory {
            panel.input().read(cx).focus_handle(cx).focus(w, cx);
        }
    }

    pub(super) fn reconcile_workspace_tools(&mut self) {
        if self.tool_activity.directory.as_ref().is_some_and(|panel| {
            panel.generation != self.saved.generation
                || self.workspace_tools_target().as_ref() != Some(&panel.owner)
        }) {
            self.tool_activity.directory = None;
        }
    }

    pub(super) fn open_workspace_tools(
        &mut self,
        owner: Selection,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.workspace_tools_target().as_ref() != Some(&owner)
            || self.workspace_tools_open()
            || native_composition()
            || self.composer.composing(w, cx)
        {
            return;
        }
        let mut search = |hint: &'static str| {
            let input = cx.new(|cx| {
                InputState::new(w, cx).placeholder(hint).validate(|s, _| {
                    s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
                })
            });
            let watch = cx.subscribe_in(&input, w, |v, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(panel) = v.tool_activity.directory.as_mut() {
                        panel.expanded = None;
                        panel.keyboard_selection = None;
                        cx.notify();
                    }
                }
            });
            (input, watch)
        };
        let (query, first) = search("Search tools, diagnostics, history…");
        let (operations_query, second) = search("Find an operation…");
        query.read(cx).focus_handle(cx).focus(w, cx);
        self.tool_activity.directory = Some(WorkspaceTools {
            owner,
            generation: self.saved.generation.clone(),
            page: ToolPage::Directory,
            expanded: None,
            keyboard_selection: None,
            query,
            operations_query,
            _watch: [first, second],
        });
        cx.notify();
    }

    pub(super) fn close_workspace_tools(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tool_activity.directory = None;
        if let Some(focus) = self.composer.focus_input(cx) {
            focus.focus(w, cx);
        } else {
            self.keyboard.history.focus(w, cx);
        }
        cx.notify();
    }

    fn workspace_tools_page(&mut self, page: ToolPage, w: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_workspace_tools();
        let Some(panel) = self.tool_activity.directory.as_mut() else {
            return;
        };
        if native_composition()
            || panel
                .input()
                .update(cx, |f, cx| f.marked_text_range(w, cx).is_some())
        {
            return;
        }
        panel.page = page;
        panel.keyboard_selection = None;
        panel.input().read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    fn show_workspace_control(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_workspace_tools();
        let Some(panel) = &self.tool_activity.directory else {
            return;
        };
        let Some(entry) = TOOLS.get(index) else {
            return;
        };
        if panel.page != ToolPage::Directory
            || !entry.matches(&panel.query.read(cx).value())
            || entry.unavailable(self, &panel.owner).is_some()
            || self.busy()
            || native_composition()
            || panel
                .query
                .update(cx, |f, cx| f.marked_text_range(w, cx).is_some())
        {
            return;
        }
        if entry.target == Destination::Semantic {
            self.workspace_tools_page(ToolPage::Navigation, w, cx);
            return;
        }
        let owner = panel.owner.clone();
        self.close_workspace_tools(w, cx);
        match entry.target {
            Destination::Context => self.open_guidance(SavedGuidanceField::Project, w, cx),
            Destination::SourceSearch => {
                self.open_source_search(w, cx);
            }
            Destination::History => {
                if !self.chat_library.is_open() {
                    self.search_project_chats(w, cx);
                }
                self.chat_library.focus_search(w, cx);
            }
            Destination::Checks | Destination::Output => {
                self.show_workspace_checks(entry.target == Destination::Output, w, cx)
            }
            Destination::Checkpoints => self.read_checkpoint(None, w, cx),
            Destination::Worktrees => self.load_managed_worktrees(w, cx),
            Destination::Reviewers => self.local_cli.show_connection(),
            Destination::Goals => self.edit_goal(None, w, cx),
            Destination::Extensions => {
                self.select_customize_tab("mcp", w, cx);
            }
            Destination::SourceReview => self.open_demand_source_review(w, cx),
            Destination::Activity => self.load_tool_activity(owner, 0, None, cx),
            Destination::Semantic | Destination::Dynamic => {}
        }
        cx.notify();
    }

    fn launch_source_operation(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_workspace_tools();
        let Some(panel) = &self.tool_activity.directory else { return };
        let Some(source) = TOOLS.iter().find(|e| e.target == Destination::SourceSearch) else { return };
        if self.busy() || source.unavailable(self, &panel.owner).is_some()
            || native_composition()
            || panel.input().update(cx, |f,cx| f.marked_text_range(w,cx).is_some())
            || !matching_operations(panel.page, &panel.input().read(cx).value()).any(|op| op.0 == name)
        { return; }
        let operation = SourceOperation::named(name);
        if operation.is_none() && !matches!(name, "workspace_symbols" | "document_symbols" | "syntax_diagnostics") { return; }
        self.close_workspace_tools(w, cx);
        self.open_source_operation(operation, name, w, cx);
    }

    pub(super) fn render_workspace_tools(&self, cx: &mut Context<Self>) -> gpui_kit::Stateful<Div> {
        let Some(panel) = &self.tool_activity.directory else {
            return div().id("ordinary.workspace.tools.empty");
        };
        let directory = panel.page == ToolPage::Directory;
        let title = if directory {
            "Workspace tools"
        } else {
            "Explore workspace operations"
        };
        let mut heading = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .id("ordinary.workspace.tools.title")
                    .role(Role::Heading)
                    .aria_label(title)
                    .text_xl()
                    .child(title),
            )
            .child(
                Button::new("ordinary.workspace.tools.return")
                    .label("Back to chat")
                    .on_activate(
                        false,
                        cx.listener(|v, _, w, cx| {
                            if v.workspace_tools_open() && !native_composition() {
                                v.close_workspace_tools(w, cx);
                            }
                        }),
                    ),
            );
        if !directory {
            heading = heading.child(
                Button::new("ordinary.workspace.tools.back")
                    .label("Back to workspace tools")
                    .on_activate(
                        false,
                        cx.listener(|v, _, w, cx| {
                            v.workspace_tools_page(ToolPage::Directory, w, cx)
                        }),
                    ),
            );
        }
        for (id, label, page) in [
            (
                "ordinary.workspace.tools.nav",
                "Navigation",
                ToolPage::Navigation,
            ),
            (
                "ordinary.workspace.tools.analysis",
                "Analysis + batches",
                ToolPage::Analysis,
            ),
        ] {
            heading = heading.child(
                Button::new(id)
                    .label(label)
                    .selected(panel.page == page)
                    .on_activate(
                        false,
                        cx.listener(move |v, _, w, cx| v.workspace_tools_page(page, w, cx)),
                    ),
            );
        }

        let prompt = if directory {
            "Search workspace tools"
        } else {
            "Search workspace operations"
        };
        let input = panel.input().clone();
        let keyboard_identity = input.entity_id();
        let mut content = div()
            .id("ordinary.workspace.tools.keyboard")
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if event.is_held || event.prefer_character_input || key.modifiers.control || key.modifiers.alt
                    || key.modifiers.shift || key.modifiers.platform || native_composition()
                    || !w.is_visible() || !w.is_window_active() || view.busy() { return; }
                if !matches!(key.key.as_str(), "up" | "down" | "enter") { return; }
                view.reconcile_workspace_tools();
                let Some(panel) = view.tool_activity.directory.as_ref() else { return; };
                if panel.page != ToolPage::Directory || panel.query.entity_id() != keyboard_identity
                    || !panel.query.read(cx).focus_handle(cx).is_focused(w)
                    || panel.query.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
                let query = panel.query.read(cx).value();
                let eligible = TOOLS.iter().enumerate().filter_map(|(index, entry)|
                    (entry.matches(&query) && entry.unavailable(view, &panel.owner).is_none()).then_some(index))
                    .collect::<Vec<_>>();
                let selected = panel.keyboard_selection.filter(|index| eligible.contains(index));
                if key.key.as_str() == "enter" {
                    let Some(index) = selected else { return; };
                    w.prevent_default(); cx.stop_propagation();
                    view.show_workspace_control(index, w, cx);
                } else {
                    let next = workspace_tool_step(&eligible, selected, key.key.as_str() == "up");
                    w.prevent_default(); cx.stop_propagation();
                    if let Some(panel) = view.tool_activity.directory.as_mut() { panel.keyboard_selection = next; }
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .flex_1()
            .p_3()
            .child(heading)
            .child(Input::new(panel.input()).aria_label(prompt));
        let mut list = div()
            .id(if directory {
                "ordinary.workspace.tools.list"
            } else {
                "ordinary.workspace.operations.list"
            })
            .role(Role::Group)
            .aria_label(title)
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let query = panel.input().read(cx).value().to_string();
        let mut count = 0usize;
        if directory {
            content = content.child("Inspect inputs and limits before opening a control. Tools and permissions stay unchanged until you review an action.")
                .child("In the search field, use Up or Down to select an available tool and Enter to open it.");
            for (index, entry) in TOOLS.iter().enumerate().filter(|(_, e)| e.matches(&query)) {
                count += 1;
                let reason = entry.unavailable(self, &panel.owner);
                let expanded = panel.expanded == Some(index);
                let keyboard_selected = panel.keyboard_selection == Some(index) && reason.is_none();
                let mut actions = div().flex().items_center().flex_wrap().gap_2().child(
                    Button::new(("ordinary.workspace.tools.details", index))
                        .label(format!(
                            "{} · {}",
                            entry.title,
                            if expanded {
                                "Hide details"
                            } else {
                                "Inputs and limits"
                            }
                        ))
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(panel) = &mut v.tool_activity.directory {
                                    panel.expanded = (!expanded).then_some(index);
                                    cx.notify();
                                }
                            }),
                        ),
                );
                if entry.target != Destination::Dynamic {
                    let label = if entry.target == Destination::Semantic {
                        "Open code navigation".to_owned()
                    } else {
                        format!("Open {}", entry.title)
                    };
                    let identity = panel.query.entity_id();
                    actions = actions.child(
                        Button::new(("ordinary.workspace.tools.launch", index))
                            .label(label)
                            .on_activate(
                                reason.is_some() || self.busy(),
                                cx.listener(move |v, _, w, cx| {
                                    if v.tool_activity
                                        .directory
                                        .as_ref()
                                        .is_some_and(|p| p.query.entity_id() == identity)
                                    {
                                        v.show_workspace_control(index, w, cx);
                                    }
                                }),
                            ),
                    );
                }
                if let Some(reason) = reason {
                    actions = actions.child(reason);
                }
                let mut item = div()
                    .id(("ordinary.workspace.tools.row", index))
                    .role(Role::Group)
                    .aria_label(entry.title)
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_2()
                    .child(actions)
                    .child(if keyboard_selected { "Selected for keyboard navigation" } else { "" })
                    .child(entry.summary);
                if expanded {
                    item = item
                        .child(format!("Input · {}", entry.input))
                        .child(format!("Result and limits · {}", entry.result));
                }
                if expanded && entry.target == Destination::Dynamic {
                    use musebench_core::workspace_mcp::{reviewed_tool_catalog, Toolset};
                    item = item.child("Fixed gateway catalog · Available only through a separately reviewed workspace connection. Model availability is unknown.");
                    for (set, label) in [(Toolset::Navigation, "navigation-v1"), (Toolset::Analysis, "analysis-v1")] {
                        let catalog = reviewed_tool_catalog(set);
                        if let Some(tools) = catalog["tools"].as_array() {
                            for tool in tools {
                                if let (Some(name), Some(description)) = (tool["name"].as_str(), tool["description"].as_str()) {
                                    item = item.child(format!("{label} · {name} · {description}"));
                                }
                            }
                        }
                    }
                    item = item.child("Deferred native model-tool registration · Unsupported: no verified native extension contract. External source tools · Unknown until separately reviewed; this catalog does not connect to them.");
                }
                list = list.child(item);
            }
        } else {
            content = content.child("Search for a JS/TS name, then choose a source position by project path, line and UTF-16 column. Lines and columns start at 1.")
                .child("Navigation follows local imports in reviewed files. Shadowed names may appear in results. Full TypeScript type analysis is unavailable.");
            if panel.page == ToolPage::Analysis {
                content = content.child("Outline or check up to eight files together. Syntax checks use Tree-sitter without running project code.");
            }
            let reason = TOOLS.iter().find(|e| e.target == Destination::SourceSearch)
                .and_then(|source| source.unavailable(self, &panel.owner));
            if let Some(message) = reason { content = content.child(message); }
            for (name, summary, input) in matching_operations(panel.page, &query) {
                count += 1;
                let label = name.replace('_', " ");
                let mut item = div()
                        .id(SharedString::from(format!(
                            "ordinary.workspace.operation.{name}"
                        )))
                        .role(Role::Group)
                        .aria_label(label.clone())
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded_md()
                        .p_2()
                        .child(format!("{label} · {input}"))
                        .child(summary);
                let action = SourceOperation::named(name).map(SourceOperation::label)
                    .or_else(|| (name == "syntax_diagnostics").then_some("Check file syntax"))
                    .or_else(|| (name == "document_symbols").then_some("Open document outline"))
                    .or_else(|| (name == "workspace_symbols").then_some("Search declarations"));
                if let Some(action) = action {
                    let identity = panel.operations_query.entity_id();
                    item = item.child(Button::new(SharedString::from(format!("ordinary.workspace.operation.open.{name}")))
                        .label(action)
                        .on_activate(reason.is_some() || self.busy(), cx.listener(move |view, _, w, cx| {
                            if view.tool_activity.directory.as_ref()
                                .is_some_and(|p| p.operations_query.entity_id() == identity) {
                                view.launch_source_operation(name, w, cx);
                            }
                        })));
                } else {
                    item = item.child("Unavailable in this build");
                }
                list = list.child(item);
            }
        }
        let selected_title = if directory { panel.keyboard_selection.and_then(|index| TOOLS.get(index))
            .filter(|entry| entry.matches(&query) && entry.unavailable(self, &panel.owner).is_none())
            .map(|entry| entry.title) } else { None };
        let status = match (count, directory) {
            (0, true) => "No matching tools.".to_owned(),
            (0, false) => "No matching operations.".to_owned(),
            (1, _) => "1 result".to_owned(),
            _ => format!("{count} results"),
        };
        let status = selected_title.map_or(status.clone(), |title| format!("{status} · Selected {title}. Press Enter to open."));
        content
            .child(
                div()
                    .id("ordinary.workspace.tools.count")
                    .role(Role::Status)
                    .aria_label(status.clone())
                    .child(status),
            )
            .child(list)
    }
}

#[cfg(test)]
mod workspace_tool_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn operation_sets_and_all_term_matching_follow_workspace_analysis() {
        let nav = matching_operations(ToolPage::Navigation, "")
            .map(|op| op.0)
            .collect::<Vec<_>>();
        assert_eq!(nav, ["definition", "references", "implementation", "hover"]);
        assert_eq!(matching_operations(ToolPage::Analysis, "").count(), 7);
        assert!(matching_operations(ToolPage::Navigation, "syntax")
            .next()
            .is_none());
        let matches =
            matching_operations(ToolPage::Analysis, "  ERRORS\u{feff}syntax_diagnostics  ")
                .map(|op| op.0)
                .collect::<Vec<_>>();
        assert_eq!(matches, ["syntax_diagnostics"]);
        assert!(matching_operations(ToolPage::Analysis, "syntax hover")
            .next()
            .is_none());
    }

    #[::core::prelude::v1::test]
    fn workspace_tool_keyboard_selection_wraps_available_entries_and_recovers_stale_selection() {
        assert_eq!(workspace_tool_step(&[], None, false), None);
        assert_eq!(workspace_tool_step(&[1, 4, 7], None, false), Some(1));
        assert_eq!(workspace_tool_step(&[1, 4, 7], None, true), Some(7));
        assert_eq!(workspace_tool_step(&[1, 4, 7], Some(7), false), Some(1));
        assert_eq!(workspace_tool_step(&[1, 4, 7], Some(1), true), Some(7));
        assert_eq!(workspace_tool_step(&[1, 7], Some(4), false), Some(1));
    }

    #[::core::prelude::v1::test]
    fn directory_search_includes_input_and_result_limits() {
        assert!(TOOLS
            .iter()
            .any(|tool| tool.target == Destination::Output && tool.matches("QUERY expiry")));
        assert!(!TOOLS
            .iter()
            .any(|tool| tool.matches("unlisted_tool_command")));
    }
}
