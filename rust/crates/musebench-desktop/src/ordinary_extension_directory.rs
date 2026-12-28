use super::*;
use gpui_kit::component::Icon;

pub(super) fn manage_label(kind: &str) -> &'static str {
    match kind {
        "plugins" | "skills" => "Installed",
        "connectors" => "My apps",
        "mcp" => "Configured",
        _ => "Project hooks",
    }
}

// Only bundled catalog IDs can open a publisher URL. Never turn a search,
// imported manifest or server response into a navigation target.
pub(super) fn source_url(entry: &Entry) -> Option<String> {
    let mut parts = entry.id.splitn(3, ':');
    let (kind, owner, path) = (parts.next()?, parts.next()?, parts.next()?);
    if path.split('/').any(|s| s.is_empty() || s == "." || s == ".." ||
        !s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))) {
        return None;
    }
    let base = match (kind, owner) {
        ("plugin", "anthropics") => "anthropics/claude-plugins-official/tree/main/plugins",
        ("plugin", "obra") if path == "superpowers" =>
            return Some("https://github.com/obra/superpowers".into()),
        ("plugin", "openai") if path == "developers" =>
            return Some("https://github.com/openai/plugins/tree/main/plugins/openai-developers".into()),
        ("skill", "openai/skills") => "openai/skills/tree/main/skills/.curated",
        ("skill", "anthropics/skills") => "anthropics/skills/tree/main/skills",
        ("skill", "vercel-labs/agent-skills") => "vercel-labs/agent-skills/tree/main/skills",
        ("skill", "obra/superpowers") => "obra/superpowers/tree/main/skills",
        ("skill", "github/awesome-copilot") => "github/awesome-copilot/tree/main",
        ("plugin" | "skill", "wshobson/agents") => "wshobson/agents/tree/main",
        _ => return None,
    };
    Some(format!("https://github.com/{base}/{path}"))
}

pub(super) fn caption(entry: &Entry) -> &str {
    match entry.title.as_str() {
        "Run project checks" => "Run tests before finishing",
        "Inspect Git changes" => "Summarize the working tree",
        "Check project context" => "Check Git status before a prompt",
        "Check whitespace" => "Catch whitespace errors",
        "Check staged changes" => "Check staged edits before commit",
        "List changed files" => "List modified files",
        "Summarize change size" => "Count added and removed lines",
        "Check branch context" => "Show the current branch",
        "Review latest commit" => "Read the latest commit",
        "code-review" => "Find bugs in pending changes",
        "commit-commands" => "Prepare commits and pull requests",
        "feature-dev" => "Plan and build a feature",
        "plugin-dev" => "Build and validate plugins",
        "Superpowers" => "Plan, test and debug changes",
        "frontend-design" => "Design web interfaces",
        "code-simplifier" => "Simplify code without changing behavior",
        "pr-review-toolkit" => "Review pull requests",
        "claude-md-management" => "Maintain project instructions",
        "skill-creator" => "Create and refine skills",
        "mcp-server-dev" | "mcp-builder" => "Build MCP servers",
        "playground" => "Prototype interactive ideas",
        "OpenAI Developers" => "Build with OpenAI APIs",
        "grafana-observability" => "Investigate service health",
        "reviewops-auditor-benchmark" => "Evaluate review quality",
        "react-native-to-swiftui" => "Port screens to SwiftUI",
        "gh-fix-ci" => "Diagnose failed GitHub Actions",
        "gh-address-comments" => "Resolve review feedback",
        "security-best-practices" => "Check code for security risks",
        "security-threat-model" => "Map threats and trust boundaries",
        "security-ownership-map" => "Identify code owners",
        "playwright" | "Playwright" => "Test browser interactions",
        "pdf" if entry.publisher == "openai" => "OpenAI · Work with PDFs",
        "pdf" => "Anthropic · Work with PDFs",
        "aspnet-core" => "Build ASP.NET web apps",
        "winui-app" => "Create Windows apps",
        "hatch-pet" => "Codex companion guide",
        "define-goal" => "Set a goal in Codex",
        "migrate-to-codex" => "Move a workflow to Codex",
        "webapp-testing" => "Test local web apps",
        "doc-coauthoring" => "Draft documents together",
        "docx" => "Edit Word documents",
        "pptx" => "Design slide decks",
        "xlsx" => "Work with spreadsheets",
        "internal-comms" => "Write team updates",
        "react-best-practices" => "Improve React performance",
        "composition-patterns" => "Compose reusable components",
        "react-native-skills" => "Build mobile apps",
        "web-design-guidelines" => "Review web UI quality",
        "canvas-design" => "Create posters and visuals",
        "theme-factory" => "Style documents and slides",
        "algorithmic-art" => "Generate art with code",
        "slack-gif-creator" => "Create GIFs for Slack",
        "brand-guidelines" => "Apply brand styles",
        "systematic-debugging" => "Trace bugs to their cause",
        "test-driven-development" => "Write tests before code",
        "writing-plans" => "Break work into steps",
        "verification-before-completion" => "Verify results before handoff",
        "jupyter-notebook" => "Create and edit notebooks",
        "speech" => "Turn text into speech",
        "transcribe" => "Turn recordings into text",
        "Gmail" | "Outlook Email" => "Find and organize email",
        "Google Drive" => "Find files and documents",
        "Google Calendar" | "Outlook Calendar" => "Find events and plan meetings",
        "Google Contacts" => "Look up contact details",
        "Slack" | "Microsoft Teams" => "Find team conversations",
        "SharePoint" => "Browse documents and sites",
        "Canva" => "Create and edit designs",
        "HubSpot" => "Explore customers and deals",
        "Asana" => "Track projects and tasks",
        "OpenAI Docs" => "Search OpenAI API docs",
        "Context7" => "Look up library docs",
        "Linear" => "Read issues and projects",
        "Figma" => "Explore design files",
        "Notion" => "Find workspace pages",
        "Sentry" => "Investigate errors",
        "GitHub" => "Explore repositories and issues",
        "Vercel" => "Check deployments",
        "Cloudflare" => "Explore cloud resources",
        "Supabase" => "Work with database projects",
        "Stripe" => "Explore payment data",
        "Atlassian" => "Search Jira and Confluence",
        "Neon" => "Work with Postgres",
        "Todoist" => "Organize tasks",
        "Intercom" => "Find support conversations",
        "Cloudflare Docs" => "Search Cloudflare docs",
        "Microsoft Learn" => "Search Microsoft docs",
        "Airtable" => "Explore bases and records",
        "Webflow" => "Work with sites and CMS",
        "Chrome DevTools" => "Inspect browser behavior",
        "Neo4j" => "Explore graph data",
        "Grafana" => "Explore dashboards",
        "Firecrawl" => "Extract web content",
        "PostHog" => "Explore product analytics",
        _ => entry.summary.trim_end_matches('.'),
    }
}

pub(super) fn category_label(key: &str) -> &'static str {
    match key {
        "developer-tools" => "Development",
        "ai" => "AI",
        "quality" => "Quality",
        "workflows" => "Workflows",
        "productivity" => "Productivity",
        "documents" => "Documents",
        "business" => "Business",
        "design" => "Design",
        "data" => "Data",
        "cloud" => "Cloud",
        "research" => "Research",
        "" => "All",
        "@setup" => "Quick setup",
        _ => "Other",
    }
}

pub(super) fn topics(kind: &str) -> Vec<&'static str> {
    let mut keys: Vec<_> = catalog()
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.category.as_str())
        .collect();
    keys.sort_unstable_by_key(|key| category_label(key));
    keys.dedup();
    keys.insert(0, "");
    keys
}

pub(super) fn filtered(kind: &str, query: &str, topic: &str) -> Vec<&'static Entry> {
    let mut rows = results(kind, query);
    if topic == "@setup" {
        rows.retain(|e| servers::has_recipe(e));
    } else if !topic.is_empty() {
        rows.retain(|e| e.category == topic);
    }
    rows
}

pub(super) fn mark(entry: &Entry, cx: &App) -> AnyElement {
    macro_rules! logo {
        ($svg:expr) => {{
            static ICON: OnceLock<Arc<Image>> = OnceLock::new();
            let mark = ICON.get_or_init(|| {
                let svg = $svg;
                Arc::new(Image::from_bytes(ImageFormat::Svg, svg.as_bytes().to_vec()))
            });
            return div()
                .size(px(38.))
                .flex_none()
                .rounded(px(12.))
                .bg(rgb(0xf6f7fa))
                .flex()
                .items_center()
                .justify_center()
                .child(img(mark.clone()).size(px(24.)))
                .into_any_element();
        }};
    }
    if matches!(
        entry.title.as_str(),
        "Gmail"
            | "Google Calendar"
            | "Google Drive"
            | "Google Contacts"
            | "Outlook Email"
            | "Outlook Calendar"
    ) {
        return crate::ordinary_startup_view::connection_mark(&entry.title);
    }
    let key = entry.title.to_ascii_lowercase().replace([' ', '-'], "");
    match key.as_str() {
        "ghfixci" | "ghaddresscomments" => logo!(include_str!("../../../../src/ui/assets/extension-icons/github.svg")),
        "asana" => logo!(include_str!("../../../../src/ui/assets/extension-icons/asana.svg")),
        "atlassian" => logo!(include_str!("../../../../src/ui/assets/extension-icons/atlassian.svg")),
        "cloudflare" | "cloudflaredocs" => logo!(include_str!("../../../../src/ui/assets/extension-icons/cloudflare.svg")),
        "figma" => logo!(include_str!("../../../../src/ui/assets/extension-icons/figma.svg")),
        "github" => logo!(include_str!("../../../../src/ui/assets/extension-icons/github.svg")),
        "hubspot" => logo!(include_str!("../../../../src/ui/assets/extension-icons/hubspot.svg")),
        "linear" => logo!(include_str!("../../../../src/ui/assets/extension-icons/linear.svg")),
        "notion" => logo!(include_str!("../../../../src/ui/assets/extension-icons/notion.svg")),
        "sentry" => logo!(include_str!("../../../../src/ui/assets/extension-icons/sentry.svg")),
        "stripe" => logo!(include_str!("../../../../src/ui/assets/extension-icons/stripe.svg")),
        "supabase" => logo!(include_str!("../../../../src/ui/assets/extension-icons/supabase.svg")),
        "todoist" => logo!(include_str!("../../../../src/ui/assets/extension-icons/todoist.svg")),
        "vercel" => logo!(include_str!("../../../../src/ui/assets/extension-icons/vercel.svg")),
        _ => {}
    }
    let color = match entry.title.as_str() {
        "frontend-design" | "playground" | "skill-creator" => 0xd65caa,
        "Superpowers" | "gh-address-comments" | "Check branch context" => 0x956bea,
        "code-review" | "playwright" | "Run project checks" => 0x498ff6,
        "feature-dev" | "Check project context" => 0xd88a30,
        _ => match entry.category.as_str() {
        "design" => 0xd65caa,
        "research" | "ai" => 0x956bea,
        "workflows" => 0x299e8e,
        "documents" | "business" => 0xd88a30,
        "quality" => 0x3bac67,
        "cloud" => 0x398acb,
        "data" => 0xa570eb,
        _ => 0x498ff6,
        },
    };
    let tint: gpui_kit::Hsla = rgb(color).into();
    let icon = match entry.title.as_str() {
        "frontend-design" => ShellIcon::Palette,
        "feature-dev" => ShellIcon::Lightbulb,
        "code-simplifier" => ShellIcon::CodeXml,
        "skill-creator" | "claude-md-management" => ShellIcon::NotebookPen,
        "security-best-practices" | "security-threat-model" => ShellIcon::ListChecks,
        "security-ownership-map" => ShellIcon::GitFork,
        "playwright" | "Playwright" => ShellIcon::Globe,
        "Superpowers" => super::ShellIcon::Sparkles,
        "Run project checks" => ShellIcon::ListChecks,
        "Review latest commit" | "Check project context" => ShellIcon::Search,
        "Summarize change size" => ShellIcon::ChartColumn,
        "Inspect Git changes" | "Check branch context" | "Check staged changes" => super::ShellIcon::GitFork,
        "List changed files" | "Check whitespace" => super::ShellIcon::FileDiff,
        _ => extension_icon(entry),
    };
    let mut foreground = tint;
    foreground.l = if cx.theme().is_dark() { 0.72 } else { 0.39 };
    div()
        .size(px(38.))
        .rounded(px(12.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(tint.opacity(0.14))
        .child(Icon::new(icon).size(px(20.)).text_color(foreground))
        .into_any_element()
}
