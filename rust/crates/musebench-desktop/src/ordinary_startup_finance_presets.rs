//! Session-only, user-selected transaction filters, scoped to the reviewed ledger.
use super::*;

const MAX_PRESETS: usize = 6;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FilterPreset {
    generation: u64,
    revision: i64,
    monthly: bool,
    account: String,
    currency: String,
    month: String,
    query: String,
    minimum: String,
    maximum: String,
    start: String,
    end: String,
    flow: &'static str,
    status: &'static str,
    sort: &'static str,
    matching: Option<&'static str>,
}

impl FilterPreset {
    fn capture(view: &FinanceBrowse, cx: &Context<OrdinaryStartupView>) -> Option<Self> {
        view.current_activity_page(cx)?;
        let ActivitySource::Ledger(revision) = view.activity_source()? else { return None; };
        let form = view.activity.form.as_ref()?;
        if form.focus.is_some() || view.activity.detail.is_some() { return None; }
        Some(Self {
            generation: view.generation,
            revision,
            monthly: view.activity.monthly,
            account: form.account.clone(),
            currency: form.currency.read(cx).value().trim().to_ascii_uppercase(),
            month: form.month.read(cx).value().trim().to_owned(),
            query: form.query.read(cx).value().to_string(),
            minimum: form.minimum.read(cx).value().trim().to_owned(),
            maximum: form.maximum.read(cx).value().trim().to_owned(),
            start: form.start.read(cx).value().trim().to_owned(),
            end: form.end.read(cx).value().trim().to_owned(),
            flow: form.flow,
            status: form.status,
            sort: form.sort,
            matching: form.matching,
        })
    }

    fn belongs_to(&self, view: &FinanceBrowse) -> bool {
        self.generation == view.generation
            && view.activity_source() == Some(ActivitySource::Ledger(self.revision))
    }

    fn matches_scope(&self, view: &FinanceBrowse, cx: &App) -> bool {
        self.belongs_to(view)
            && view.activity.monthly == self.monthly
            && view.activity.detail.is_none()
            && view.activity.form.as_ref().is_some_and(|form| {
                form.focus.is_none() && form.account == self.account
                    && form.currency.read(cx).value().trim().to_ascii_uppercase() == self.currency
                    && (!self.monthly || form.month.read(cx).value().trim() == self.month)
            })
            && (self.account.is_empty() || view.activity_accounts().is_some_and(|rows| {
                rows.iter().any(|row| row["id"] == self.account)
            }))
    }

    fn description(&self, view: &FinanceBrowse) -> String {
        let account = if self.account.is_empty() { "All accounts".to_owned() }
            else { view.activity_account_name(&self.account) };
        let currency = if self.currency.is_empty() { "All currencies" } else { &self.currency };
        let mut terms = vec![account, currency.to_owned()];
        if !self.month.is_empty() { terms.push(self.month.clone()); }
        if !self.start.is_empty() { terms.push(format!("From {}", self.start)); }
        if !self.end.is_empty() { terms.push(format!("Through {}", self.end)); }
        if !self.query.is_empty() {
            let query: String = self.query.chars().take(80).collect();
            let suffix = if query.len() < self.query.len() { "…" } else { "" };
            terms.push(format!("Search {query}{suffix}"));
        }
        if !self.minimum.is_empty() { terms.push(format!("Minimum {}", self.minimum)); }
        if !self.maximum.is_empty() { terms.push(format!("Maximum {}", self.maximum)); }
        if !self.flow.is_empty() { terms.push(format!("Flow {}", self.flow)); }
        if self.status != "all" { terms.push(format!("Status {}", self.status)); }
        if let Some(matching) = self.matching { terms.push(format!("Transfer match {matching}")); }
        terms.push(format!("Sort {}", self.sort));
        terms.join(" · ")
    }
}

impl FinanceBrowse {
    fn preset_ready(&self) -> bool {
        !self.busy && !self.requires_reopen && !self.modal_active() && !self.csv.active()
            && !self.correction.active() && self.owner.is_some() && self.example.is_none()
            && !self.activity.pending_query && self.activity.detail.is_none()
    }

    fn preset_composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.activity.form.as_ref().is_some_and(|form| {
            [&form.query, &form.minimum, &form.maximum, &form.currency, &form.month, &form.start, &form.end]
                .into_iter().any(|field| field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()))
        })
    }

    fn remember_preset(&mut self, preset: &FilterPreset, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if !self.preset_ready() || self.preset_composing(w, cx)
            || FilterPreset::capture(self, cx).as_ref() != Some(preset) { return; }
        self.filter_presets.retain(|saved| {
            saved.generation == preset.generation && saved.revision == preset.revision && saved != preset
        });
        self.filter_presets.insert(0, preset.clone());
        self.filter_presets.truncate(MAX_PRESETS);
        cx.notify();
    }

    fn apply_preset(&mut self, scope: &ActivityScope, preset: &FilterPreset, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if !self.preset_ready() || !scope.current(self, cx) || !preset.matches_scope(self, cx)
            || !self.filter_presets.contains(preset) || self.preset_composing(w, cx) { return; }
        let Some(form) = self.activity.form.as_mut() else { return; };
        form._changes.clear();
        self.activity.debounce = None;
        self.activity.pending_query = false;
        for (field, value) in [
            (&form.query, &preset.query), (&form.minimum, &preset.minimum),
            (&form.maximum, &preset.maximum), (&form.month, &preset.month),
            (&form.start, &preset.start), (&form.end, &preset.end),
        ] {
            field.update(cx, |input, cx| input.set_value(value.clone(), w, cx));
        }
        form.flow = preset.flow;
        form.status = preset.status;
        form.sort = preset.sort;
        form.matching = preset.matching;
        form._changes = activity_subscriptions(
            [&form.query, &form.minimum, &form.maximum, &form.currency, &form.month, &form.start, &form.end],
            self.activity.monthly, w, cx,
        );
        self.activity.page = None;
        self.activity.offset = 0;
        self.activity.currency_offset = 0;
        self.activity.import_receipt = None;
        self.filter_presets.retain(|saved| saved != preset);
        self.filter_presets.insert(0, preset.clone());
        self.load_activity(Page::First, w, cx);
        cx.notify();
    }

    pub(super) fn preset_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(scope) = self.activity.form.as_ref().and_then(|form| self.activity_scope(form, cx)) else { return panel; };
        let current = FilterPreset::capture(self, cx);
        let available = self.preset_ready();
        panel = panel.child(finance_text("startup.finance.presets.heading", Role::Heading, "Remembered filters"))
            .child(finance_text("startup.finance.presets.scope", Role::Group,
                "Remember filters for this account, currency and ledger revision during this session. Monthly filters also use the selected month."))
            .child(Button::new("startup.finance.presets.remember")
                .label("Remember current filters")
                .on_activate(!available || current.is_none(), cx.listener(move |this, _, w, cx| {
                    if let Some(preset) = &current { this.finance.remember_preset(preset, w, cx); }
                })));
        let visible: Vec<_> = self.filter_presets.iter().filter(|preset| preset.matches_scope(self, cx)).collect();
        for (index, preset) in visible.into_iter().enumerate() {
            let apply = preset.clone();
            let remove = preset.clone();
            let apply_scope = scope.clone();
            let remove_scope = scope.clone();
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(finance_text(format!("startup.finance.presets.{index}.scope"), Role::Group, preset.description(self)))
                .child(Button::new(format!("startup.finance.presets.{index}.apply"))
                    .label("Apply remembered filters")
                    .on_activate(!available, cx.listener(move |this, _, w, cx| {
                        this.finance.apply_preset(&apply_scope, &apply, w, cx);
                    })))
                .child(Button::new(format!("startup.finance.presets.{index}.remove"))
                    .label("Remove remembered filters")
                    .on_activate(!available, cx.listener(move |this, _, _, cx| {
                        let finance = &mut this.finance;
                        if finance.preset_ready() && remove_scope.current(finance, cx) && remove.matches_scope(finance, cx) {
                            finance.filter_presets.retain(|saved| saved != &remove);
                            cx.notify();
                        }
                    }))));
        }
        panel
    }
}