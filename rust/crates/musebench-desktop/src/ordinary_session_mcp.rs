//! Session configuration snapshots only. No tool call, connection, or OAuth probe.
use super::*;
use musebench_core::msp_inventory::Server;

const PAGE: usize = 10;

// Only these fixed labels can enter the support summary. A server name can
// contain arbitrary user data, even after escaping presentation controls.
const FACETS: [(&str, &[(&str, &str)]); 3] = [
    ("Source", &[("settings", "Settings"), ("session", "This session"),
        ("plugin", "Plugin"), ("unknown", "Unknown source")]),
    ("Transport", &[("stdio", "Local process"), ("streamableHttp", "HTTP"),
        ("unknown", "Unknown transport")]),
    ("Sign-in", &[("loggedIn", "Signed in"), ("loggedOut", "Signed out"),
        ("notSupported", "OAuth unsupported"), ("unknown", "Sign-in unknown")]),
];

fn field(server: &Server, index: usize) -> &'static str {
    let value = [server.source, server.transport, server.oauth][index];
    if FACETS[index].1.iter().any(|&(key, _)| value == key) {
        value
    } else {
        "unknown"
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Filters([Option<&'static str>; 3]);

impl Filters {
    fn matches(self, server: &Server) -> bool {
        self.0.iter().enumerate().all(|(i, key)| key.is_none_or(|k| field(server, i) == k))
    }

    fn toggle(mut self, index: usize, value: &'static str) -> Self {
        self.0[index] = (self.0[index] != Some(value)).then_some(value);
        self
    }
}

fn counts_only(inventory: &Inventory, read_at: &str) -> String {
    let time = chrono::DateTime::parse_from_rfc3339(read_at)
        .map(|t| t.with_timezone(&chrono::Utc).format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|_| "time unavailable".into());
    let mut lines = vec![
        format!("Session MCP configuration snapshot · {time}"),
        format!("{} rows counted · {} omitted", inventory.servers.len(), inventory.omitted),
    ];
    for (index, (group, options)) in FACETS.iter().enumerate() {
        let values = options.iter().filter_map(|&(key, label)| {
            let n = inventory.servers.iter().filter(|s| field(s, index) == key).count();
            (n > 0).then(|| format!("{label} {n}"))
        }).collect::<Vec<_>>();
        if !values.is_empty() {
            lines.push(format!("{group} · {}", values.join(", ")));
        }
    }
    lines.push("Counts cover the full displayed snapshot. Tool availability was not checked.".into());
    lines.join("\n")
}

#[derive(Default, PartialEq, Eq)]
enum State {
    #[default]
    Unread,
    Reading,
    Available,
    Dismissed,
    Unsupported,
    Failed,
}

#[derive(Default)]
pub(super) struct Review {
    session: String,
    state: State,
    last: Option<(Inventory, String)>,
    offset: usize,
    filters: Filters,
    stamp: Arc<()>,
}

pub(super) fn current(live: &Live, session: &str) -> bool {
    live.stopped.is_none() && live.owners.as_ref().is_some_and(|owner| {
        !owner.needs_recovery && owner.peer.terminal().is_none()
            && owner.peer.opened().verified_binding() && owner.peer.opened().session_id == session
    })
}

fn selected_view_current(view:&OrdinaryStartupView)->bool {
    view.section==Section::Code && !view.closing && !view.local_cli.uncertain
        && view.cli_target().as_ref().is_some_and(|target| view.local_cli.owner.as_ref()==Some(target)
            && view.local_cli.live.owners.as_ref().is_some_and(|owner| target.project_id==owner.peer.opened().project
                && target.task_id.as_deref()==Some(owner.peer.opened().task.as_str())))
}

fn facts(server: &Server) -> String {
    FACETS.iter().enumerate().filter_map(|(i, (_, options))| {
        options.iter().find_map(|&(key, label)| (field(server, i) == key).then_some(label))
    }).collect::<Vec<_>>().join(" · ")
}

impl Review {
    /// Describe the saved read outcome; this does not verify server reachability.
    pub(super) fn monitor_status(&self, session: &str, current: bool) -> &'static str {
        if !current || self.session != session { return "MCP inventory: not verified for this session."; }
        match &self.state {
            State::Unread => "MCP inventory: not read.",
            State::Reading => "MCP inventory: read in progress.",
            State::Available => "MCP inventory: a configuration snapshot was read; tool availability is unverified.",
            State::Dismissed => "MCP inventory: the displayed snapshot was dismissed; refresh to read again.",
            State::Unsupported => "MCP inventory: this host did not provide the inventory method.",
            State::Failed => "MCP inventory: the last read failed; any earlier snapshot may be stale.",
        }
    }
    pub(super) fn begin(&mut self, session: &str) {
        if self.session != session {
            *self = Self { session: session.into(), ..Default::default() };
        }
        self.state = State::Reading;
        self.stamp = Arc::new(());
    }

    pub(super) fn finish(&mut self, result: Result<Option<(Inventory, String)>, ()>) -> String {
        self.stamp = Arc::new(());
        match result {
            Ok(Some((rows, time))) => {
                let total = rows.servers.len() + rows.omitted;
                self.last = Some((rows, time));
                self.state = State::Available;
                self.offset = 0;
                self.filters = Filters::default();
                format!("{total} MCP servers reported for this session.")
            }
            Ok(None) => {
                self.state = State::Unsupported;
                "This Muse host does not support session MCP inventory.".into()
            }
            Err(()) => {
                self.state = State::Failed;
                "MCP inventory could not be verified. Refresh to try again.".into()
            }
        }
    }

    // Drop the displayed names as well as filters and queued action identity.
    // This only changes the local presentation; it never contacts a server.
    fn dismiss(&mut self) -> bool {
        if self.state == State::Reading || self.last.is_none() { return false; }
        self.last = None;
        self.offset = 0;
        self.filters = Filters::default();
        self.state = State::Dismissed;
        self.stamp = Arc::new(());
        true
    }

    pub(super) fn button_label(&self, live: &Live) -> &'static str {
        if self.state != State::Unread && current(live, &self.session) {
            "Refresh MCP inventory"
        } else {
            "Read connected tool servers"
        }
    }

    fn page_button(
        &self, id: impl Into<String>, label: impl Into<String>, offset: usize, filters: Filters,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let stamp = self.stamp.clone();
        let label: String = label.into();
        let id: String = id.into();
        Button::new(SharedString::from(id)).label(label).on_activate(self.state == State::Reading, cx.listener(
            move |view, _, _, cx| {
                if !selected_view_current(view) { return; }
                let live = &mut view.local_cli.live;
                if !Arc::ptr_eq(&stamp, &live.servers.stamp) || !current(live, &live.servers.session) {
                    return;
                }
                live.servers.offset = offset;
                live.servers.filters = filters;
                live.servers.stamp = Arc::new(());
                cx.notify();
            }
        ))
    }

    pub(super) fn panel(&self, live: &Live, cx: &mut Context<OrdinaryStartupView>) -> Option<Div> {
        if self.state == State::Unread || !current(live, &self.session) {
            return None;
        }
        let mut panel = div().flex().flex_col().gap_1().min_w_0().child(
            div().id("ordinary.saved.cli.mcp.heading").role(Role::Heading)
                .child("Session MCP servers")
        );
        let warning = match self.state {
            State::Reading => Some("Reading session configuration…"),
            State::Dismissed => Some("Snapshot dismissed. Refresh to read the session configuration again."),
            State::Failed => Some("Refresh failed. Sign-in state could not be verified."),
            State::Unsupported => Some("The host reported that MCP inventory is unsupported."),
            _ => None,
        };
        if let Some(text) = warning {
            panel = panel.child(div().id("ordinary.saved.cli.mcp.warning").role(Role::Status).child(text));
        }
        let Some((inventory, read_at)) = &self.last else { return Some(panel) };
        let time = chrono::DateTime::parse_from_rfc3339(read_at)
            .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S %:z").to_string())
            .unwrap_or_else(|_| "time unavailable".into());
        panel = panel.child(format!("Last successful read · {time}"))
            .child("Configuration snapshot only. Sign-in may change. Tool availability was not tested.");
        let dismiss_stamp = self.stamp.clone();
        panel = panel.child(Button::new("ordinary.saved.cli.mcp.dismiss")
            .label("Hide and discard snapshot")
            .on_activate(self.state == State::Reading, cx.listener(move |view, _, window, cx| {
                if !selected_view_current(view) || !window.is_window_active() || !window.is_visible() { return; }
                let live = &mut view.local_cli.live;
                if !Arc::ptr_eq(&dismiss_stamp, &live.servers.stamp)
                    || !current(live, &live.servers.session) { return; }
                if live.servers.dismiss() {
                    view.local_cli.notice = "Session MCP snapshot discarded from this view.".into();
                    cx.notify();
                }
            })));
        let stamp = self.stamp.clone();
        panel = panel.child(Button::new("ordinary.saved.cli.mcp.copy-counts")
            .label("Copy snapshot counts without server names")
            .on_activate(self.state != State::Available, cx.listener(move |view, _, window, cx| {
                if !selected_view_current(view) { return; }
                let live = &view.local_cli.live;
                let review = &live.servers;
                if !window.is_window_active() || !window.is_visible() || view.closing
                    || !Arc::ptr_eq(&stamp, &review.stamp) || review.state != State::Available
                    || !current(live, &review.session) { return; }
                let Some((rows, time)) = &review.last else { return };
                cx.write_to_clipboard(ClipboardItem::new_string(counts_only(rows, time)));
                view.local_cli.notice = "Copied MCP counts for all displayed rows, without names or session identifiers.".into();
                cx.notify();
            })));
        if inventory.servers.is_empty() {
            panel = panel.child("No servers were reported in this snapshot.");
        } else {
            for (i, (group, options)) in FACETS.iter().enumerate() {
                let mut row = div().flex().flex_wrap().gap_1().items_center().child(*group);
                for &(key, label) in *options {
                    let count = inventory.servers.iter().filter(|s| field(s, i) == key).count();
                    if count == 0 { continue; }
                    let selected = self.filters.0[i] == Some(key);
                    let label = if selected { format!("Remove {label} ({count})") }
                        else { format!("{label} ({count})") };
                    let id = if key == "loggedOut" { "ordinary.saved.cli.mcp.oauth".to_owned() }
                        else { format!("ordinary.saved.cli.mcp.filter.{i}.{key}") };
                    row = row.child(self.page_button(id, label, 0, self.filters.toggle(i, key), cx));
                }
                panel = panel.child(row);
            }
            if self.filters != Filters::default() {
                panel = panel.child(self.page_button("ordinary.saved.cli.mcp.clear", "Clear filters",
                    0, Filters::default(), cx));
            }
            let total = inventory.servers.iter().filter(|s| self.filters.matches(s)).count();
            let summary = if total == 0 {
                "No servers match these filters. Clear a filter to see more.".into()
            } else {
                format!("{}–{} of {total} matching servers · Counts above include all {} rows",
                    self.offset + 1, (self.offset + PAGE).min(total), inventory.servers.len())
            };
            panel = panel.child(div().id("ordinary.saved.cli.mcp.matches").role(Role::Status).child(summary));
            for (i, server) in inventory.servers.iter().enumerate()
                .filter(|(_, s)| self.filters.matches(s))
                .skip(self.offset).take(PAGE)
            {
                panel = panel.child(div().id(("ordinary.saved.cli.mcp.row", i))
                    .role(Role::Group).flex().flex_col().min_w_0()
                    .child(image_tools::visible(&server.name)).child(facts(server)));
            }
            if self.offset > 0 {
                panel = panel.child(self.page_button("ordinary.saved.cli.live-previous-servers",
                    "Previous servers", self.offset.saturating_sub(PAGE), self.filters, cx));
            }
            if self.offset + PAGE < total {
                panel = panel.child(self.page_button("ordinary.saved.cli.live-more-servers",
                    "More servers", self.offset + PAGE, self.filters, cx));
            }
        }
        if inventory.omitted > 0 {
            panel = panel.child(format!("{} additional servers excluded by the display limit. Counts and filters cover displayed rows only.", inventory.omitted));
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inventory() -> Inventory {
        Inventory {
            servers: vec![Server {
                name: "example".into(), source: "session", transport: "stdio", oauth: "loggedOut",
            }],
            omitted: 2,
        }
    }

    #[::core::prelude::v1::test]
    fn session_mcp_filters_combine_replace_and_clear_without_changing_rows() {
        let rows = inventory();
        let server = &rows.servers[0];
        let combined = Filters::default().toggle(0, "session").toggle(1, "stdio").toggle(2, "loggedOut");
        assert!(combined.matches(server));
        assert!(!combined.toggle(0, "settings").matches(server));
        assert!(!combined.toggle(1, "streamableHttp").matches(server));
        assert!(!combined.toggle(2, "unknown").matches(server));
        assert!(combined.toggle(2, "loggedOut").matches(server));
        assert_eq!(rows.servers.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn session_mcp_summary_only_exposes_allowlisted_counts_and_time() {
        let mut rows = inventory();
        rows.servers[0].name = "private-name".into();
        rows.servers.push(Server {
            name: "private-name".into(), source: "private-source",
            transport: "private-transport", oauth: "private-state",
        });
        let text = counts_only(&rows, "2026-12-19T11:30:00-05:00");
        assert!(text.contains("2026-12-19 16:30:00 UTC"));
        assert!(text.contains("2 rows counted · 2 omitted"));
        assert!(text.contains("Signed out 1") && text.contains("Sign-in unknown 1"));
        assert!(!text.contains("private-"));
        assert!(!counts_only(&rows, "private-value").contains("private-"));
    }

    #[::core::prelude::v1::test]
    fn monitor_reports_snapshot_scope_without_claiming_tool_access() {
        let mut review = Review::default();
        assert!(review.monitor_status("first", true).contains("not verified"));
        review.begin("first");
        assert!(review.monitor_status("first", true).contains("in progress"));
        review.finish(Ok(Some((inventory(), "time".into()))));
        assert!(review.monitor_status("first", true).contains("availability is unverified"));
        assert!(review.monitor_status("second", true).contains("not verified"));
        assert!(review.monitor_status("first", false).contains("not verified"));
        review.begin("first"); review.finish(Err(()));
        assert!(review.monitor_status("first", true).contains("may be stale"));
        review.begin("first"); review.finish(Ok(None));
        assert!(review.monitor_status("first", true).contains("did not provide"));
    }

    #[::core::prelude::v1::test]
    fn session_mcp_retains_only_same_session_snapshots_on_failure() {
        let mut review = Review::default();
        review.begin("first");
        review.finish(Ok(Some((inventory(), "original".into()))));
        let first = review.stamp.clone();
        review.begin("first");
        assert!(!Arc::ptr_eq(&first, &review.stamp));
        review.finish(Err(()));
        assert!(review.state == State::Failed);
        assert_eq!(review.last.as_ref().unwrap().1, "original");
        review.begin("replacement");
        assert!(review.last.is_none());
        review.finish(Ok(None));
        assert!(review.state == State::Unsupported && review.last.is_none());
    }

    #[::core::prelude::v1::test]
    fn session_mcp_empty_success_replaces_rows_and_clears_filters() {
        let mut review = Review::default();
        review.begin("session");
        review.finish(Ok(Some((inventory(), "first".into()))));
        review.filters = Filters::default().toggle(2, "loggedOut");
        review.begin("session");
        review.finish(Ok(Some((Inventory { servers: vec![], omitted: 0 }, "second".into()))));
        assert!(review.state == State::Available && review.filters == Filters::default());
        let (rows, time) = review.last.unwrap();
        assert_eq!(time, "second");
        assert!(rows.servers.is_empty());
    }

    #[::core::prelude::v1::test]
    fn dismiss_removes_stale_names_and_invalidates_queued_actions() {
        let mut review = Review::default();
        review.begin("session");
        review.finish(Ok(Some((inventory(), "first".into()))));
        review.filters = Filters::default().toggle(2, "loggedOut");
        review.offset = 10;
        review.begin("session");
        assert!(!review.dismiss()); // Never race an in-flight refresh.
        review.finish(Err(()));
        let old_stamp = review.stamp.clone();
        assert!(review.dismiss());
        assert!(review.last.is_none() && review.filters == Filters::default());
        assert_eq!(review.offset, 0);
        assert!(!Arc::ptr_eq(&old_stamp, &review.stamp));
        assert!(review.monitor_status("session", true).contains("dismissed"));
        assert!(!review.dismiss());
        review.begin("session");
        review.finish(Ok(Some((inventory(), "new".into()))));
        assert!(review.state == State::Available && review.last.is_some());
    }

    #[::core::prelude::v1::test]
    fn session_mcp_unknown_values_do_not_imply_oauth_or_tool_access() {
        let mut source = inventory();
        let server = &mut source.servers[0];
        assert_eq!(facts(server), "This session · Local process · Signed out");
        server.oauth = "unknown";
        server.transport = "unknown";
        server.source = "unknown";
        assert_eq!(facts(server), "Unknown source · Unknown transport · Sign-in unknown");
    }
}
