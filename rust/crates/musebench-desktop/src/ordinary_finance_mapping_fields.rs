use super::FinanceColumns;
use gpui_kit::{component::input::InputState, *};

pub(crate) const LABELS: [&str; 5] = [
    "Date column",
    "Description column",
    "Amount column",
    "Category column (optional)",
    "Type column (optional)",
];
const DEFAULTS: [&str; 5] = ["Date", "Description", "Amount", "Category", "Type"];
pub(crate) struct MappingFields(pub [Entity<InputState>; 5]);
impl MappingFields {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self(std::array::from_fn(|i| {
            let field = cx.new(|cx| {
                InputState::new(window, cx).validate(|v, _| {
                    v.encode_utf16().count() <= 200
                        && !v.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
                })
            });
            field.update(cx, |v, cx| v.set_value(DEFAULTS[i].to_owned(), window, cx));
            field
        }))
    }
    pub(crate) fn value(&self, cx: &App) -> FinanceColumns {
        let [date, description, amount, category, kind] =
            self.0.each_ref().map(|f| f.read(cx).value().to_string());
        FinanceColumns {
            date,
            description,
            amount,
            category,
            r#type: kind,
        }
    }
    pub(crate) fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .iter()
            .any(|field| field.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()))
    }
    pub(crate) fn reset(&self, window: &mut Window, cx: &mut App) {
        for (f, v) in self.0.iter().zip(DEFAULTS) {
            f.update(cx, |field, cx| field.set_value(v.to_owned(), window, cx));
        }
    }
}
