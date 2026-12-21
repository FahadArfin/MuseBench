use super::*;

#[path = "ordinary_message_chart_data.rs"]
mod data;

pub(super) struct Chart {
    table: data::Table,
    labels: Option<usize>,
    values: Option<usize>,
    focus: FocusHandle,
}

impl Chart {
    fn choose(&mut self, value: bool, column: usize) {
        if column >= self.table.headers.len() { return; }
        if value {
            if self.table.numeric[column].is_none() { return; }
            self.values = Some(column);
            if self.labels == Some(column) { self.labels = None; }
        } else {
            self.labels = Some(column);
            if self.values == Some(column) { self.values = None; }
        }
    }

    pub(super) fn render(&self, target: &Target, cx: &mut Context<OrdinaryStartupView>) -> AnyElement {
        let mut panel = div().id("ordinary.chart.viewer").track_focus(&self.focus)
            .w_full().min_w_0().p_2().border_1().border_color(cx.theme().border)
            .rounded_md().flex().flex_col().gap_2()
            .child("Chart from reply · choose two different columns")
            .child(div().text_sm().child("Only columns containing plain decimals in every row can be values. Check units and source data before using this chart."));
        for values in [false, true] {
            let mut controls = div().flex().items_center().flex_wrap().gap_1()
                .child(if values { "Values" } else { "Labels" });
            for (column, header) in self.table.headers.iter().enumerate() {
                if values && self.table.numeric[column].is_none() { continue; }
                let selected = (if values { self.values } else { self.labels }) == Some(column);
                let title = format!("{}{}. {header}", if selected { "✓ " } else { "" }, column + 1);
                let destination = target.clone();
                let key = format!("ordinary.chart.{}.{}", if values { "values" } else { "labels" }, column);
                controls = controls.child(Button::new(SharedString::from(key)).label(title)
                    .on_activate(selected, cx.listener(move |view, _, _, cx| {
                        let Some(i) = destination.index(view) else { return };
                        let Some(reader) = &mut view.response_actions.reader else { return };
                        if reader.target != destination { return; }
                        let Content::Chart(chart) = &mut reader.content else { return };
                        chart.choose(values, column);
                        view.history_viewport.state.remeasure_items(i..i + 1);
                        cx.notify();
                    })));
            }
            panel = panel.child(controls);
        }
        if let (Some(label), Some(value)) = (self.labels, self.values) {
            let Some(numbers) = &self.table.numeric[value] else { return panel.into_any_element() };
            let bounds = data::scale(numbers);
            let zero = data::position(0., bounds);
            panel = panel.child(format!("{} by {} · all {} rows in source order",
                self.table.headers[value], self.table.headers[label], numbers.len()))
                .child(div().text_sm().child(format!("Linear scale {} to {} · zero marked · original values shown", bounds.0, bounds.1)));
            for (index, (row, &number)) in self.table.rows.iter().zip(numbers).enumerate() {
                let end = data::position(number, bounds);
                let description = format!("{}. {} · {}", index + 1, row[label], row[value]);
                panel = panel.child(div().w_full().min_w_0().flex().flex_col().gap_1()
                    .id(SharedString::from(format!("ordinary.chart.row.{index}"))).role(Role::Group).aria_label(description.clone())
                    .child(description)
                    .child(div().relative().w_full().h(px(10.)).bg(cx.theme().muted)
                        .child(div().absolute().h_full().left(relative(zero.min(end)))
                            .w(relative((zero - end).abs())).bg(cx.theme().primary))
                        .child(div().absolute().h_full().left(relative(zero))
                            .w(px(1.)).bg(cx.theme().foreground))));
            }
        }
        panel.into_any_element()
    }
}

pub(super) fn candidate(row: &Message) -> bool {
    row.role == "assistant" && row.offset == 0 && !row.capture_truncated
        && row.text_length <= BODY_UNITS && row.display_text.is_none()
        && row.text.contains('|') && row.text.contains('-')
        && row.text.lines().filter(|line| line.contains('|')).take(4).count() == 4
        && row.text.encode_utf16().count() == row.text_length
}

impl OrdinaryStartupView {
    pub(super) fn open_message_chart(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = target.index(self) else { return };
        if self.busy() || !candidate(&self.messages[i]) { return; }
        let table = match data::parse(&self.messages[i].text) {
            Ok(table) => table,
            Err(reason) => {
                self.status = reason.into();
                cx.notify();
                return;
            }
        };
        let focus = cx.focus_handle();
        let chart = Chart { table, labels: None, values: None, focus: focus.clone() };
        self.change_message_reader(target, Some(Content::Chart(chart)), cx);
        focus.focus(w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::data;

    #[::core::prelude::v1::test]
    fn message_chart_does_not_infer_numeric_identifiers() {
        let table = data::parse("ZIP|Score\n---|---\n00001|3\n00002|7").unwrap();
        assert_eq!(table.rows[0][0], "00001");
        assert!(table.numeric.iter().all(Option::is_some));
    }
}
