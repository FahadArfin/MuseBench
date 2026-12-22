use super::*;
use gpui_kit::component::Icon;

pub(super) fn labels(kind: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "plugins" => (
            "Explore plugins",
            "Find bundles of skills, tools and workflows.",
            "Installed plugins",
        ),
        "skills" => (
            "Explore skills",
            "Give Muse reusable instructions for a specific task.",
            "Your skills",
        ),
        "connectors" => (
            "Connect your apps",
            "Browse setup guides for the services you use.",
            "Connected apps",
        ),
        "mcp" => (
            "Explore servers",
            "Review how to add tools and data sources to Muse Code.",
            "Configured servers",
        ),
        _ => (
            "Hook templates",
            "Start with a draft. Review the command before enabling it.",
            "Project hooks",
        ),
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
    if !topic.is_empty() {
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
                .size(px(32.))
                .flex_none()
                .rounded_lg()
                .bg(rgb(0xf6f7fa))
                .flex()
                .items_center()
                .justify_center()
                .child(img(mark.clone()).size(px(21.)))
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
        "ghfixci" | "ghaddresscomments" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/github.svg"
        )),
        "asana" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/asana.svg"
        )),
        "atlassian" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/atlassian.svg"
        )),
        "cloudflare" | "cloudflaredocs" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/cloudflare.svg"
        )),
        "figma" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/figma.svg"
        )),
        "github" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/github.svg"
        )),
        "hubspot" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/hubspot.svg"
        )),
        "linear" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/linear.svg"
        )),
        "notion" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/notion.svg"
        )),
        "sentry" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/sentry.svg"
        )),
        "stripe" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/stripe.svg"
        )),
        "supabase" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/supabase.svg"
        )),
        "todoist" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/todoist.svg"
        )),
        "vercel" => logo!(include_str!(
            "../../../../src/ui/assets/extension-icons/vercel.svg"
        )),
        _ => {}
    }
    let color = match entry.category.as_str() {
        "design" => 0xd65caa,
        "research" | "ai" => 0x956bea,
        "workflows" => 0x299e8e,
        "documents" | "business" => 0xd88a30,
        "quality" => 0x3bac67,
        "cloud" => 0x398acb,
        "data" => 0xa570eb,
        _ => 0x498ff6,
    };
    let tint: gpui_kit::Hsla = rgb(color).into();
    let icon = match entry.title.as_str() {
        "feature-dev" | "frontend-design" => super::ShellIcon::CodeXml,
        "Superpowers" => super::ShellIcon::Sparkles,
        "Inspect Git changes" | "Check staged changes" => super::ShellIcon::GitFork,
        "List changed files" | "Check whitespace" => super::ShellIcon::FileDiff,
        _ => extension_icon(entry),
    };
    let mut foreground = tint;
    foreground.l = if cx.theme().is_dark() { 0.72 } else { 0.39 };
    div()
        .size(px(32.))
        .rounded_lg()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(tint.opacity(0.14))
        .child(Icon::new(icon).size(px(20.)).text_color(foreground))
        .into_any_element()
}
