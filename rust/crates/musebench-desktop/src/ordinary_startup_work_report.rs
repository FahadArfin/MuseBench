use super::*;
use serde_json::Value;
#[derive(Default)]
pub(super) struct Pages {
    pages: Vec<String>,
    index: usize,
}
impl Pages {
    pub(super) fn new(report: &Value) -> Self {
        let mut pages = vec![];
        let mut page = String::new();
        for (key, label) in [
            ("losses", "Conversion notes"),
            ("attributions", "Attributions"),
            ("notes", "Source notes"),
        ] {
            let Some(entries) = report[key].as_array().filter(|a| !a.is_empty()) else {
                continue;
            };
            for text in std::iter::once(label).chain(entries.iter().filter_map(Value::as_str)) {
                if !page.is_empty() {
                    page.push('\n');
                }
                for ch in text.chars() {
                    if page.len() + ch.len_utf8() > 6000 {
                        pages.push(std::mem::take(&mut page));
                    }
                    page.push(ch);
                }
            }
            page.push('\n');
        }
        if !page.is_empty() {
            pages.push(page);
        }
        Self { pages, index: 0 }
    }
    pub(super) fn render(
        &self,
        id: &'static str,
        find: for<'a> fn(&'a mut OrdinaryStartupView) -> Option<&'a mut Self>,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut body = div().flex().flex_col().gap_1();
        if let Some(text) = self.pages.get(self.index) {
            body = body.child(
                div()
                    .id(SharedString::from(format!("{id}.text")))
                    .role(Role::Group)
                    .aria_label(text.clone())
                    .child(text.clone()),
            );
        }
        for (key, label, n, show) in [
            (
                "back",
                "Previous report page",
                self.index.saturating_sub(1),
                self.index > 0,
            ),
            (
                "next",
                "Next report page",
                self.index + 1,
                self.index + 1 < self.pages.len(),
            ),
        ] {
            if show {
                body = body.child(
                    Button::new(SharedString::from(format!("{id}.{key}")))
                        .label(label)
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(p) = find(v) {
                                    if n < p.pages.len() {
                                        p.index = n;
                                        cx.notify();
                                    }
                                }
                            }),
                        ),
                );
            }
        }
        body
    }
}
