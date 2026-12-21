fn source_boundary_targets(cursor: usize, count: usize) -> (Option<usize>, Option<usize>) {
    if count == 0 || cursor >= count { return (None, None); }
    ((cursor > 0).then_some(0), (cursor + 1 < count).then_some(count - 1))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn project_source_boundary_navigation_is_bounded() {
    assert_eq!(source_boundary_targets(0, 0), (None, None));
    assert_eq!(source_boundary_targets(0, 1), (None, None));
    assert_eq!(source_boundary_targets(0, 23), (None, Some(22)));
    assert_eq!(source_boundary_targets(11, 23), (Some(0), Some(22)));
    assert_eq!(source_boundary_targets(22, 23), (Some(0), None));
    assert_eq!(source_boundary_targets(23, 23), (None, None));
}

fn source_button(
    v: &Viewer, s: &SourceSearch, id: &str, label: &str, action: SourceAction,
    disabled: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let serial = v.serial;
    let generation = s.generation;
    let mut button = Button::new(SharedString::from(format!("ordinary.project-source.{id}")));
    if id == "run" { button = button.track_focus(&s.run_focus); }
    if id == "stop" { button = button.track_focus(&s.cancel_focus); }
    button.label(label.to_owned())
        .selected(s.selected(action))
        .on_activate(disabled, cx.listener(move |this, _, w, cx| {
            this.source_action(serial, generation, action, w, cx);
        }))
}

impl OrdinaryStartupView {
    fn render_source_results(
        &self, mut panel: Stateful<Div>, v: &Viewer, s: &SourceSearch, cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = v.pending || v.saving;
        let mut controls = div().flex().flex_wrap().gap_2().items_center()
            .child(source_button(v, s, "folders", "Back to folders", SourceAction::Toggle, busy, cx))
            .child(div().id("ordinary.project-source.title").role(Role::Heading)
                .aria_label("Search project source").child("Search project source"));
        for (id, label, mode) in [
            ("literal", "Literal", ProjectSourceMode::Literal),
            ("word", "Whole word", ProjectSourceMode::WholeWord),
            ("definition", "Definitions", ProjectSourceMode::Definition),
            ("script", "JS/TS names", ProjectSourceMode::ScriptIdentifier),
            ("script-declaration", "JS/TS declarations", ProjectSourceMode::ScriptDeclaration),
            ("symbols", "Workspace symbols", ProjectSourceMode::ScriptSymbols),
            ("outline", "Document outline", ProjectSourceMode::ScriptOutline),
            ("syntax", "Check syntax", ProjectSourceMode::ScriptDiagnostics),
        ] {
            controls = controls.child(source_button(v, s, id, label, SourceAction::Mode(mode), busy, cx));
        }
        controls = controls.child(source_button(v, s, "case", "Match case", SourceAction::Case, busy || s.mode.script(), cx));
        let query = div().flex().gap_2().items_center()
            .child(div().flex_1().min_w_0().child(Input::new(&s.query)
                .aria_label(if s.mode.document() {"Project paths separated by |"} else {"Search project source text or symbol"}).disabled(busy)))
            .child(if s.job.is_some() {
                source_button(v, s, "stop", "Cancel search", SourceAction::Cancel, false, cx)
            } else {
                source_button(v, s, "run", if s.result.is_some() { "Search again" } else { "Search" },
                    SourceAction::Run, busy || (s.mode != ProjectSourceMode::ScriptSymbols && s.query.read(cx).value().trim().is_empty()), cx)
            });
        panel = panel.child(controls).child(query);
        if let Some((path, _)) = &s.link_origin {
            let origin = s.position.as_ref().map(source_location).unwrap_or_else(|| path.clone());
            panel = panel.child(div().text_sm().child(format!("Linked names in {origin}")))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Search a name or a namespace member such as Tools.format. Follows relative imports, re-exports and top-level const bindings from await import() in scanned files. Possible references may belong to another scope."));
        } else if s.mode == ProjectSourceMode::ScriptDiagnostics {
            panel = panel.child("Separate up to eight exact paths with |, for example src/App.tsx | src/main.ts. Tree-sitter flags syntax errors and missing tokens. For a missing token, the preview selects the nearest character.");
        } else if s.mode == ProjectSourceMode::ScriptOutline {
            panel = panel.child("List declarations in source order. Enter up to eight exact paths separated by |, for example src/App.tsx | src/main.ts. Match the filename’s case.");
        } else {
            panel = panel.child(Input::new(&s.path_filter).aria_label("Optional source path filter").disabled(busy))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(if s.mode==ProjectSourceMode::ScriptSymbols {
                        "Enter a name, part of a name or initials such as HT for HistoryTools. Leave blank to browse. Exact matches rank first regardless of case."
                    } else if s.mode.script(){
                        "Matches JS and TS identifiers by spelling and skips comments and quoted text. Names can refer to different scopes."
                    } else {
                        "Searches eligible UTF-8 files in the project. Definitions are estimated from source text."
                    }));
        }
        if s.mode.script() && s.mode != ProjectSourceMode::ScriptDiagnostics && (s.link_origin.is_some() || !s.hits().is_empty()) {
            let mut actions = div().flex().items_center().flex_wrap().gap_2();
            for (id, op) in [
                ("at-definition", SourceOperation::Definition),
                ("at-references", SourceOperation::References),
                ("at-implementation", SourceOperation::Implementation),
                ("at-info", SourceOperation::Hover),
            ] {
                actions = actions.child(source_button(v, s, id, op.label(), SourceAction::Navigate(op),
                    busy || (s.mode != ProjectSourceMode::ScriptSymbols && s.query.read(cx).value().trim().is_empty()), cx));
            }
            panel = panel.child(actions);
        }
        if let Some(op) = s.operation {
            let help = if s.link_origin.is_none() {
                format!("{} · Search a name. Choose a match with ↑ or ↓ or paste a location such as src/client.ts:31:5 in the path filter. Then use the action at that position.", op.label())
            } else {
                match op {
                    SourceOperation::Definition => "The declaration is located through explicit local bindings.".into(),
                    SourceOperation::References => "Imports, re-exports and possible uses are listed without the declaration.".into(),
                    SourceOperation::Implementation => "Follows explicit implements and extends clauses through named classes and interfaces. Structural typing is excluded.".into(),
                    SourceOperation::Hover => "Quick info uses local declarations and explicit annotations. Local syntax hints describe supported initializers. Shadowed names may differ.".into(),
                }
            };
            panel = panel.child(div().text_sm().child(help));
        }
        let Some(result) = &s.result else {
            return panel.child(div().text_sm().child(
                "Up to 100 matches in 500 files, 256 KiB per file and 8 MiB total. Enter starts the search."
            )).into_any_element();
        };
        if !result.document_summary.is_empty() {
            let unit=if s.mode==ProjectSourceMode::ScriptDiagnostics {"syntax issues"} else {"symbols"};
            let report=result.document_summary.iter().map(|(path,count)| match count {
                Some(n)=>format!("{path} · {unit} found {n}"),
                None=>format!("{path} · unavailable or incomplete"),
            }).collect::<Vec<_>>().join("\n");
            panel=panel.child(div().id("ordinary.project-source.files").role(Role::Status)
                .aria_label(report.clone()).max_h(px(96.)).overflow_y_scroll().text_sm().child(report));
        }
        let count = result.hits.len();
        let summary = format!(
            "{} · {} files scanned · {} KiB · {} skipped · {} ms{}",
            match count {
                0 if s.link_origin.is_some() => result.link_note.unwrap_or(
                    "No linked declaration found. Try JS/TS names for a spelling search"
                ).into(),
                0 if s.mode.document() && result.truncated => "Analysis incomplete. Check the exact paths and file limits.".into(),
                0 if s.mode == ProjectSourceMode::ScriptDiagnostics
                    && (result.skipped > 0 || result.document_summary.iter().any(|(_, count)| count.is_none())) =>
                    "No syntax errors found in analyzed files; some files were unavailable".into(),
                0 if s.mode == ProjectSourceMode::ScriptDiagnostics => "No syntax errors detected by Tree-sitter".into(),
                0 if s.mode == ProjectSourceMode::ScriptOutline => "No named declarations in these files".into(),
                0 => result.link_note.unwrap_or("No matches in scanned text").into(),
                1 => "1 match".into(),
                _ => format!("{count} matches"),
            },
            result.scanned_files, result.scanned_bytes.div_ceil(1024), result.skipped, s.elapsed.as_millis(),
            if result.truncated { " · Limit reached, results may be incomplete" } else { "" }
        );
        panel = panel.child(div().id("ordinary.project-source.summary")
            .role(Role::Status).aria_label(summary.clone()).child(summary));
        let Some(current) = result.hits.get(s.cursor) else { return panel.into_any_element() };
        let page = s.cursor / SOURCE_PAGE;
        let start = page * SOURCE_PAGE;
        let position = format!("{} of {} · {} · {}", s.cursor + 1, count, source_location(current), current.preview);
        let mut navigation = div().flex().items_center().flex_wrap().gap_2()
            .child(source_button(v, s, "page-back", "Previous page",
                SourceAction::Select(start.saturating_sub(SOURCE_PAGE)), busy || start == 0, cx))
            .child(format!("Page {} of {}", page + 1, count.div_ceil(SOURCE_PAGE)))
            .child(source_button(v, s, "page-forward", "Next page",
                SourceAction::Select(start + SOURCE_PAGE), busy || start + SOURCE_PAGE >= count, cx));
        let (first, last) = source_boundary_targets(s.cursor, count);
        for (id, label, action, unavailable) in [
            ("first", "First match", SourceAction::Select(first.unwrap_or(0)), first.is_none()),
            ("previous", "Previous match", SourceAction::Select(s.cursor.saturating_sub(1)), s.cursor == 0),
            ("next", "Next match", SourceAction::Select(s.cursor + 1), s.cursor + 1 == count),
            ("last", "Last match", SourceAction::Select(last.unwrap_or(0)), last.is_none()),
            ("open-current", "Open match", SourceAction::Open(s.cursor), false),
            ("copy", "Copy reference", SourceAction::Copy(s.cursor), false),
        ] {
            navigation = navigation.child(source_button(v, s, id, label, action, busy || unavailable, cx));
        }
        panel = panel.child(navigation)
            .child(div().id("ordinary.project-source.current").role(Role::Status).text_sm()
                .aria_label(position.clone()).child(position))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("↑ ↓ select a match · Page Up or Page Down change page · Enter opens · Esc returns to folders"));
        let mut rows = div().id(("ordinary.project-source.matches", page))
            .flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_2();
        if let Some((header, documentation)) = &result.quick_info {
            let mut info = div().id("ordinary.project-source.quick-info").flex_none().flex().flex_col()
                .gap_2().rounded_md().p_2().bg(cx.theme().muted)
                .child(format!("Declaration · {}", source_location(current)))
                .child(div().text_sm().child(header.clone()));
            if let Some(shape) = &result.initializer_shape {
                info = info.child("Initializer shape · local syntax only")
                    .child(div().text_sm().child(shape.clone()));
            }
            if let Some(text) = documentation {
                info = info.child("JSDoc").child(div().text_sm().child(text.clone()));
            }
            rows = rows.child(info);
        }
        for (index, hit) in result.hits.iter().enumerate().skip(start).take(SOURCE_PAGE) {
            let label = if let Some((role, name)) = &hit.linked {
                format!("{} · {role} · {name} · {}", index + 1, source_location(hit))
            } else {
                format!("{} · {}{}", index + 1, source_location(hit),
                    if hit.definition { " · Likely definition" } else { "" })
            };
            let mut row = div().flex().flex_col().flex_none().gap_1().items_start().rounded_md().p_2();
            if index == s.cursor { row = row.bg(cx.theme().muted); }
            rows = rows.child(row
                .child(source_button(v, s, &format!("hit.{index}"), &label, SourceAction::Open(index), busy, cx))
                .child(div().text_sm().child(hit.preview.clone())));
        }
        panel.child(rows).into_any_element()
    }

    pub(super) fn source_preview_bar(
        &self, v: &Viewer, doc: &Snapshot, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !(matches!(doc.content, Content::Text(_)) || v.show_source && matches!(doc.content, Content::Html(_))) {
            return None;
        }
        let s = v.project.as_ref().filter(|b| !b.from_message && b.owner.is_some() && b.page.is_some())?.search.as_ref()?;
        if self.selected.as_ref() != Some(&s.owner) || self.selected != self.saved.sidebar.active { return None; }
        let blocked = disabled || v.comments.active || !v.comments.rows.is_empty()
            || v.comments.writing || v.comments.capturing || v.comments.speech_busy();
        let mut bar = div().flex().flex_wrap().gap_2().items_center();
        for (id, label, mode) in [
            ("selected", "Search selected text", ProjectSourceMode::Literal),
            ("occurrences", "Find whole-word occurrences", ProjectSourceMode::WholeWord),
            ("definitions", "Find likely definitions", ProjectSourceMode::Definition),
        ] {
            bar = bar.child(source_button(v, s, id, label,
                SourceAction::FromSelection(mode, doc.stamp, None), blocked, cx));
        }
        if doc.name.rsplit_once('.').is_some_and(|(_, ext)| matches!(
            ext.to_ascii_lowercase().as_str(), "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
        )) {
            bar = bar.child(source_button(v, s, "links", "Find JS/TS definition and references",
                SourceAction::FromSelection(ProjectSourceMode::ScriptLinks, doc.stamp, None), blocked, cx))
                .child(source_button(v, s, "selected-implementation", "Find implementations of selection",
                    SourceAction::FromSelection(ProjectSourceMode::ScriptLinks, doc.stamp, Some(SourceOperation::Implementation)), blocked, cx))
                .child(source_button(v, s, "selected-info", "Quick info for selection",
                    SourceAction::FromSelection(ProjectSourceMode::ScriptLinks, doc.stamp, Some(SourceOperation::Hover)), blocked, cx));
        }
        let Some(index) = s.preview else { return Some(bar) };
        let hits = s.hits();
        let hit = hits.get(index)?;
        if hit.hash != doc.sha {
            return Some(bar.child("Source changed since this search. Return to results and search again."));
        }
        let status = format!("Project match {} of {} · {}", index + 1, hits.len(), source_location(hit));
        bar = bar.child(div().id("ordinary.project-source.preview").role(Role::Status)
            .aria_label(status.clone()).child(status));
        if matches!(s.mode, ProjectSourceMode::ScriptIdentifier | ProjectSourceMode::ScriptDeclaration | ProjectSourceMode::ScriptOutline | ProjectSourceMode::ScriptSymbols) {
            for (id, op) in [
                ("preview-definition", SourceOperation::Definition),
                ("preview-references", SourceOperation::References),
                ("preview-implementation", SourceOperation::Implementation),
                ("preview-info", SourceOperation::Hover),
            ] {
                bar = bar.child(source_button(v, s, id, op.label(), SourceAction::Navigate(op), blocked, cx));
            }
        }
        for (id, label, action, unavailable) in [
            ("preview-previous", "Previous project match", SourceAction::Open(index.saturating_sub(1)), blocked || index == 0),
            ("preview-next", "Next project match", SourceAction::Open(index + 1), blocked || index + 1 >= hits.len()),
            ("preview-reveal", "Show project match", SourceAction::Open(index), blocked),
            ("preview-copy", "Copy reference", SourceAction::Copy(index), disabled),
        ] {
            bar = bar.child(source_button(v, s, id, label, action, unavailable, cx));
        }
        Some(bar)
    }
}
