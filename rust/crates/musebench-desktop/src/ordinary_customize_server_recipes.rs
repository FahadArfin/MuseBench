//! Only the HTTPS recipes shipped by src/shared/extension-catalog.mjs.
//! The directory supplies presentation, never a destination or credentials.
use super::*;

pub(super) struct Recipe {
    id: &'static str,
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    url: &'static str,
    pub(super) oauth: bool,
}

const RECIPES: &[Recipe] = &[
    Recipe { id: "mcp:openai-docs", name: "openai-docs", title: "OpenAI Docs", url: "https://developers.openai.com/mcp", oauth: false },
    Recipe { id: "mcp:cloudflare-docs", name: "cloudflare-docs", title: "Cloudflare Docs", url: "https://docs.mcp.cloudflare.com/mcp", oauth: false },
    Recipe { id: "mcp:microsoft-learn", name: "microsoft-learn", title: "Microsoft Learn", url: "https://learn.microsoft.com/api/mcp", oauth: false },
    Recipe { id: "mcp:context7", name: "context7", title: "Context7", url: "https://mcp.context7.com/mcp", oauth: true },
    Recipe { id: "mcp:linear", name: "linear", title: "Linear", url: "https://mcp.linear.app/mcp/readonly", oauth: true },
    Recipe { id: "mcp:notion", name: "notion", title: "Notion", url: "https://mcp.notion.com/mcp", oauth: true },
    Recipe { id: "mcp:sentry", name: "sentry", title: "Sentry", url: "https://mcp.sentry.dev/mcp", oauth: true },
    Recipe { id: "setup:stripe", name: "stripe", title: "Stripe", url: "https://mcp.stripe.com/", oauth: true },
    Recipe { id: "mcp:atlassian", name: "atlassian", title: "Atlassian", url: "https://mcp.atlassian.com/v2/mcp", oauth: true },
    Recipe { id: "mcp:neon", name: "neon", title: "Neon", url: "https://mcp.neon.tech/mcp", oauth: true },
    Recipe { id: "mcp:todoist", name: "todoist", title: "Todoist", url: "https://ai.todoist.net/mcp", oauth: true },
    Recipe { id: "mcp:intercom", name: "intercom", title: "Intercom", url: "https://mcp.intercom.com/mcp", oauth: true },
    Recipe { id: "setup:cloudflare", name: "cloudflare", title: "Cloudflare", url: "https://mcp.cloudflare.com/mcp", oauth: true },
    Recipe { id: "mcp:airtable", name: "airtable", title: "Airtable", url: "https://mcp.airtable.com/mcp", oauth: true },
    Recipe { id: "mcp:webflow", name: "webflow", title: "Webflow", url: "https://mcp.webflow.com/mcp", oauth: true },
];

impl Recipe {
    fn resolve(entry: &Entry) -> Option<&'static Self> {
        if entry.compatibility != "recipe"
            || catalog().iter().filter(|row| row.id == entry.id).count() != 1 {
            return None;
        }
        RECIPES.iter().find(|recipe| {
            entry.title == recipe.title && entry.publisher == recipe.title
                && match entry.kind.as_str() {
                    "mcp" => entry.id == recipe.id,
                    "connectors" => recipe.oauth && entry.id.strip_prefix("connector:") == Some(recipe.name),
                    _ => false,
                }
        })
    }
    pub(super) fn draft(&self) -> Result<ServerDraft, &'static str> {
        let draft = ServerDraft::Https { name: self.name.into(), url: self.url.into() };
        if draft.validated().as_ref().ok() != Some(&draft) {
            return Err("This recommendation is unavailable for local setup.");
        }
        Ok(draft)
    }
}

// Only the exact canonical endpoint can inherit a public documentation
// exception. A server's name alone says nothing about its sign-in policy.
pub(super) fn sign_in_note(draft: &ServerDraft) -> &'static str {
    let Ok(ServerDraft::Https { url, .. }) = draft.validated() else {
        return "Sign-in requirements could not be determined.";
    };
    match RECIPES.iter().find(|recipe| recipe.url == url) {
        Some(recipe) if !recipe.oauth => "Public documentation endpoint. No provider sign-in is required.",
        Some(_) => "Provider OAuth is required. Use the official Muse CLI after approval. This screen does not sign you in or verify tool access.",
        None => "Check the publisher’s sign-in requirements. Use the official Muse CLI for supported OAuth sign-in after approval.",
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::customize) fn server_recipe_controls(
        &self, entry: &'static Entry, busy: bool, cx: &mut Context<Self>,
    ) -> Option<Div> {
        let recipe = Recipe::resolve(entry)?;
        let draft = recipe.draft().ok()?;
        let selection = self.selected.clone();
        let generation = self.saved.generation.clone();
        let root = self.saved.sidebar.active_project_root.clone();
        let stamp = self.customize.servers.stamp.clone();
        let blocked = busy || self.customize.confirm || self.customize.servers.form.is_some()
            || selection != self.saved.sidebar.active;
        Some(div().flex().flex_col().gap_1()
            .child(format!("HTTPS server · {}", recipe.url))
            .child(sign_in_note(&draft))
            .child(Button::new(SharedString::from(format!("settings.customize.recipe.{}", entry.id)))
                .label(format!("Review {} server setup", recipe.title))
                .on_activate(blocked, cx.listener(move |view, _, w, cx| {
                    let state = &view.customize;
                    if view.busy() || view.closing || view.opening || view.section != Section::Appearance
                        || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
                        || view.selected != selection || view.saved.sidebar.active != selection
                        || view.saved.generation != generation || view.saved.sidebar.active_project_root != root
                        || state.pending || state.confirm || state.project_mcp.active()
                        || state.servers.form.is_some() || state.server_edits(cx)
                        || !Arc::ptr_eq(&state.servers.stamp, &stamp)
                        || state.shown_tab() != Some(entry.kind.as_str())
                        || state.details.as_deref() != Some(entry.id.as_str())
                        || !directory::filtered(state.kind, state.query.read(cx).value().as_ref(), state.topic).into_iter()
                            .skip(state.offset).take(30).any(|row| std::ptr::eq(row, entry)) {
                        return;
                    }
                    let Some(current) = Recipe::resolve(entry) else { return; };
                    if state.kind != "mcp" && !view.select_customize_tab("mcp", w, cx) { return; }
                    let Some(binding) = Binding::current(view) else { return; };
                    // Re-inspect even if a prior settings page had a usable
                    // review. No proposal exists until the user asks for one.
                    view.customize.servers = Pane {
                        binding: Some(binding), recipe: Some(current), ..Default::default()
                    };
                    view.inspect_servers(true, cx);
                }))))
    }
}
