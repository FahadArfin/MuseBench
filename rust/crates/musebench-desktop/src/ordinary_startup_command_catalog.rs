//! Local counterparts of the Code command menu and its aliases. Entries are
//! fixed actions. Text following a slash is never a process or tool name.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    aliases: &'static str,
}

const fn command(id: &'static str, label: &'static str, hint: &'static str, aliases: &'static str) -> Command {
    Command { id, label, hint, aliases }
}

const COMMANDS: &[Command] = &[
    command("tools", "Workspace tools", "Find tools and inspect their inputs, results and limits", ""),
    command("fast", "Fast", "Choose Low in chat run options for quicker replies", ""),
    command("feedback", "Feedback", "Prepare a local feedback report", "bug"),
    command("goal", "Goal", "Review this chat’s objective", ""),
    command("mcp", "MCP", "Inspect external tool servers", ""),
    command("memories", "Memories", "Edit workspace instructions", "memory"),
    command("model", "Model", "Review the requested model and chat run options", ""),
    command("pet", "Pet", "Desktop pets are managed by Codex", "pets"),
    command("plan", "Plan mode", "Switch modes or prepare a plan request", ""),
    command("reasoning", "Reasoning", "Choose how deeply Muse thinks in chat run options", "effort"),
    command("side", "New side chat", "Review a linked chat with an optional starting draft", "btw"),
    command("fork", "Fork chat", "Choose where to branch this chat", "branch"),
    command("sketch", "Sketch", "Use the draft image controls to attach an existing drawing", ""),
    command("status", "Status", "Inspect this chat’s connection and access", "pwd cwd debug-config warnings"),
    command("context", "Project context", "Review project instructions", "files instructions"),
    command("usage", "Usage & billing", "Open account usage and billing settings", "cost billing stats upgrade"),
    command("approval", "Approval access", "Review approval policy in chat run options", "permissions approvals"),
    command("skills", "Skills", "Browse installed Muse skills", ""),
    command("new", "New chat", "Start a chat in the selected project", "clear reset"),
    command("resume", "Resume", "Search saved chats", "search"),
    command("rename", "Rename", "Review a new name for this chat", ""),
    command("review", "Review changes", "Inspect changes in the selected project", "diff"),
    command("preview", "Preview", "Open a local document preview", ""),
    command("checks", "Checks", "Review named project tests and builds", "test"),
    command("checkpoints", "Checkpoints", "Inspect saved revisions", ""),
    command("copy", "Copy response", "Copy the latest complete Muse reply", ""),
    command("export", "Export chat", "Choose a destination for this conversation as Markdown", ""),
    command("recap", "Recap", "Draft a request for a conversation summary", "compact"),
    command("init", "Project instructions", "Draft a request for project guidance", ""),
    command("settings", "Settings", "Customize MuseBench", "config"),
    command("theme", "Theme", "Choose System, Light or Dark", ""),
    command("connect", "Muse connection", "Review connection setup", "login doctor debug setup-default-sandbox sandbox"),
    command("disconnect", "Disconnect", "Review this chat’s active connection before disconnecting", ""),
    command("stop", "Stop", "Review the active Muse request and its stop control", ""),
    command("project", "Choose project", "Open the project directory", "cd"),
    command("imports", "Imported chats", "Browse local copies or review an export", "import"),
    command("home", "Code home", "Browse recent chats and projects", ""),
    command("tasks", "Project overview", "Browse projects and saved chats", "ps"),
    command("help", "Help", if cfg!(feature = "standalone") {
        "Browse composer commands. Ctrl+P opens the command palette; /shortcuts opens the keyboard reference."
    } else {
        "Browse composer commands and open the keyboard reference with /shortcuts."
    }, ""),
    command("plugins", "Plugins", "Manage installed plugins", "apps connectors"),
    command("customize", "Customize", "Browse skills, connectors, plugins and MCP", ""),
    command("hooks", "Hooks", "Inspect lifecycle hook settings", ""),
    command("agents", "Agents", "Inspect saved tool and agent activity", "subagents agent batch background bg subtask"),
    command("logout", "Sign out", "Review account settings without signing out", ""),
    command("rewind", "Rewind", "Inspect checkpoints before restoring anything", "restore"),
    command("worktree", "Worktree", "Review managed project worktrees", ""),
    command("approve", "Review approval", "Inspect pending requests without answering them", ""),
    command("voice", "Voice", "Open dictation and saved transcripts", ""),
    command("mention", "Mention file", "Search project files to attach", ""),
    command("exit", "Close window", "Close with the usual draft and background settings", "quit"),
    command("shortcuts", "Keyboard shortcuts", "Keyboard reference: F6/Shift+F6 cycle visible workspace areas including the sidebar; Ctrl+Tab switches chats; Alt+Shift+Up/Down reorders rows.", ""),
    command("workflows", "Workflows", "Review saved workflows", ""),
];

const THEMES: &[Command] = &[
    command("system", "System", "Follow the Windows theme", ""),
    command("light", "Light", "Use the light theme", ""),
    command("dark", "Dark", "Use the dark theme", ""),
];

impl Command {
    fn exact(&self, query: &str) -> bool {
        self.id == query || self.aliases.split_ascii_whitespace().any(|a| a == query)
    }
}

pub(super) fn exact(query: &str) -> Option<Command> {
    COMMANDS.iter().copied().find(|c| c.exact(query))
}

pub(super) fn theme(query: &str) -> Option<Command> {
    THEMES.iter().copied().find(|c| c.id == query)
}

pub(super) fn choices(query: &str, help: bool, themes: bool) -> Vec<Command> {
    if themes { return THEMES.to_vec(); }
    if help || query.is_empty() { return COMMANDS.to_vec(); }
    let mut entries: Vec<_> = COMMANDS.iter().copied().filter(|c| {
        c.id.contains(query) || c.aliases.contains(query)
            || c.label.to_lowercase().contains(query) || c.hint.to_lowercase().contains(query)
    }).collect();
    entries.sort_by_key(|c| !c.exact(query));
    entries
}

pub(super) struct Line<'a> {
    pub name: String,
    pub args: String,
    pub prefix: &'a str,
    pub original_args: &'a str,
    pub last: bool,
    pub source_line: std::ops::RangeInclusive<usize>,
}

// Match commandLines in src/shared/slash-commands.mjs. Parse the first
// command on submission, including subsequent lines as its arguments.
// Slashes in prose, paths, URLs and fenced examples remain normal text.
pub(super) fn parse(value: &str) -> Option<Line<'_>> {
    parse_line(value, false)
}

pub(super) fn last_line(value: &str) -> Option<Line<'_>> {
    parse_line(value, true)
}

fn parse_line(value: &str, last_only: bool) -> Option<Line<'_>> {
    if !value.contains('/') { return None; }
    let mut fence: Option<(u8, usize)> = None;
    let mut at = 0;
    for line in value.split('\n') {
        let start = at;
        at += line.len() + 1;
        let left = line.trim_start();
        if line[..line.len() - left.len()].chars().count() <= 3 {
            if let Some(&mark) = left.as_bytes().first().filter(|&&c| c == 96 || c == b'~') {
                let width = left.bytes().take_while(|&c| c == mark).count();
                if width >= 3 {
                    match fence {
                        None => fence = Some((mark, width)),
                        Some((open, count)) if mark == open && width >= count
                            && left[width..].trim().is_empty() => fence = None,
                        _ => {}
                    }
                    continue;
                }
            }
        }
        if fence.is_some() || (last_only && at <= value.len()) { continue; }
        let Some(raw) = line.trim().strip_prefix('/') else { continue };
        let split = raw.find([' ', '\t']).unwrap_or(raw.len());
        let name = &raw[..split];
        let explicit_skill = name.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("skill:"));
        if !name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b':' | b'-')
            || explicit_skill && matches!(c, b'_' | b'.' | b'/')) { continue; }
        let args = raw[split..].trim();
        let tail = value.get(at..).unwrap_or("").trim();
        let remainder = &value[start + line.len() - left.len() + 1 + name.len()..];
        return Some(Line {
            name: name.to_ascii_lowercase(),
            args: [args, tail].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
            prefix: value[..start].strip_suffix("\r\n")
                .or_else(|| value[..start].strip_suffix('\n')).unwrap_or(&value[..start]),
            original_args: remainder.strip_prefix("\r\n")
                .or_else(|| remainder.strip_prefix([' ', '\t', '\n'])).unwrap_or(remainder),
            last: at > value.len(),
            source_line: start..=start + line.len(),
        });
    }
    None
}
