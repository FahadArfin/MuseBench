use super::*;
use crate::ordinary_code_actor::{
    finance_mapping_fields::{MappingFields, LABELS},
    FinanceColumns,
};
pub(super) struct MappingUi {
    pub expanded: bool,
    fields: MappingFields,
    _subscriptions: Vec<Subscription>,
}
impl MappingUi {
    pub fn new(window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> Self {
        let fields = MappingFields::new(window, cx);
        let subscriptions = fields
            .0
            .iter()
            .map(|field| {
                cx.subscribe_in(field, window, |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.finance.changed();
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            expanded: false,
            fields,
            _subscriptions: subscriptions,
        }
    }
    pub fn value(&self, cx: &Context<OrdinaryCodeView>) -> FinanceColumns {
        self.fields.value(cx)
    }
    pub fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> bool {
        self.fields.composing(window, cx)
    }
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) {
        self.fields.reset(window, cx);
        self.expanded = false;
    }
}
impl OrdinaryCodeView {
    pub(super) fn finance_mapping_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(
            Button::new("ordinary.finance.mapping")
                .label(if self.finance.mapping.expanded {
                    "Hide CSV column mapping"
                } else {
                    "CSV column mapping"
                })
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.finance.mapping.expanded = !this.finance.mapping.expanded;
                    cx.notify();
                })),
        );
        if self.finance.mapping.expanded {
            panel=panel.child("Enter matching CSV header names. Leave Category or Type blank to ignore it. Type values: expense, income, refund, transfer.");
            for (field, label) in self.finance.mapping.fields.0.iter().zip(LABELS) {
                panel = panel
                    .child(label)
                    .child(Input::new(field).aria_label(label).disabled(busy));
            }
        }
        panel
    }
}
