use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use super::design;
use gpui_kit::{component::{ActiveTheme as _,button::{Button,ButtonVariants as _}}, *};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use musebench_platform::ordinary_profile::FinanceBankAction;
use serde_json::{json, Value};

#[path = "ordinary_startup_finance_statements.rs"]
mod statements;

#[derive(Copy, Clone, PartialEq)]
enum Table {
    Accounts,
    ArchivedSources,
    ArchivedAccounts,
    ArchivedTransactions,
    ArchivedCurrencies,
    ArchivedCurrency([u8; 3]),
    Budgets(&'static str),
    Recurring,
    Forecast(&'static str),
    Duplicates,
}

impl Table {
    fn archived(self) -> bool {
        matches!(self, Self::ArchivedSources | Self::ArchivedAccounts
            | Self::ArchivedTransactions | Self::ArchivedCurrencies | Self::ArchivedCurrency(_))
    }
    fn title(self) -> &'static str {
        match self {
            Self::Accounts => "Account details",
            Self::ArchivedSources => "Archived bank statements",
            Self::ArchivedAccounts => "Archived bank balances",
            Self::ArchivedTransactions | Self::ArchivedCurrency(_) => "Archived bank transactions",
            Self::ArchivedCurrencies => "Archived totals by currency",
            Self::Budgets(_) => "Monthly category budgets",
            Self::Recurring => "Recurring patterns",
            Self::Forecast(_) => "Recurring charge calendar",
            Self::Duplicates => "Possible duplicate charges",
        }
    }
    fn size(self) -> usize {
        match self {
            Self::Accounts
            | Self::ArchivedSources
            | Self::ArchivedAccounts
            | Self::ArchivedCurrencies
            | Self::ArchivedCurrency(_)
            | Self::ArchivedTransactions => 20,
            Self::Budgets(_) => 50,
            Self::Forecast(_) => musebench_core::finance::ordinary_forecast::PAGE_SIZE,
            Self::Recurring | Self::Duplicates => 4,
        }
    }
}

pub(super) struct TablePage {
    kind: Table,
    offset: usize,
    currency: String,
    month: String,
    today: String,
    data: Option<Value>,
    absent: bool,
}

fn review_day(page: Option<&TablePage>, kind: Table, month: &str, currency: &str) -> Option<String> {
    let page = page?;
    let same_review = matches!((page.kind, kind),
        (Table::Budgets(_), Table::Budgets(_)) | (Table::Forecast(_), Table::Forecast(_)));
    (same_review && page.month == month && page.currency == currency).then(|| page.today.clone())
}

fn is_current_table(page: Option<&TablePage>, kind: Table, offset: usize) -> bool {
    page.is_some_and(|page| page.kind == kind && page.offset == offset)
}

fn may_restart_archive(page:Option<&TablePage>, kind:Table, offset:usize) -> bool {
    kind.archived() && page.is_some_and(|page|page.kind==kind && page.offset==offset && !page.absent && page.data.is_none())
}

impl FinanceBrowse {
    pub(super) fn primary_navigation(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut nav = div().id("startup.finance.browse.navigation").role(Role::Group)
            .aria_label("Finance navigation").w_full().flex().flex_wrap().items_center().gap_1()
            .pb_2().border_b_1().border_color(cx.theme().border)
            .child(div().rounded(px(8.)).px(px(12.)).py(px(7.))
                .bg(if cx.theme().is_dark() { rgb(0x263b56) } else { rgb(0xe7f1ff) })
                .text_color(design::blue(cx)).font_weight(FontWeight::SEMIBOLD).child("Overview"))
            .child(Button::new("startup.finance.transactions.open").ghost().compact().label("Transactions")
                .on_activate(self.busy, cx.listener(|this, _, w, cx| this.finance.open_activity(true, w, cx))));
        for (id, label, kind) in [
            ("startup.finance.accounts.browse", "Accounts", Table::Accounts),
            ("startup.finance.budgets.browse", "Budgets", Table::Budgets("all")),
            ("startup.finance.recurring.browse", "Recurring", Table::Recurring),
            ("startup.finance.forecast.browse", "Upcoming", Table::Forecast("forecast-30")),
        ] {
            nav = nav.child(Button::new(id).ghost().compact().label(label)
                .on_activate(self.busy, cx.listener(move |this, _, _, cx| this.finance.open_table(kind, 0, cx))));
        }
        div().child(nav)
    }

    pub(super) fn additional_table_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        div().flex().flex_wrap().gap_2()
            .child(Button::new("startup.finance.statements.browse").ghost().compact().label("Archived statements")
                .on_activate(self.busy, cx.listener(|this, _, _, cx| this.finance.open_table(Table::ArchivedSources, 0, cx))))
            .child(Button::new("startup.finance.duplicates.browse").ghost().compact().label("Possible duplicates")
                .on_activate(self.busy, cx.listener(|this, _, _, cx| this.finance.open_table(Table::Duplicates, 0, cx))))
    }

    // A refreshed archive search must not return to a page from the old snapshot.
    pub(super) fn install_refreshed_archive_sources(&mut self, data:Value) {
        self.table=Some(TablePage { kind:Table::ArchivedSources, offset:0,
            currency:self.currency.clone().unwrap_or_else(|| "USD".into()), month:self.month.clone(),
            today:chrono::Utc::now().date_naive().to_string(),
            data:Some(data), absent:false });
    }

    pub(super) fn table_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, kind) in [
            (
                "startup.finance.accounts.browse",
                "View account details",
                Table::Accounts,
            ),
            (
                "startup.finance.statements.browse",
                "View archived bank statements",
                Table::ArchivedSources,
            ),
            (
                "startup.finance.budgets.browse",
                "View monthly budgets",
                Table::Budgets("all"),
            ),
            (
                "startup.finance.recurring.browse",
                "View recurring patterns",
                Table::Recurring,
            ),
            (
                "startup.finance.forecast.browse",
                "Upcoming charges",
                Table::Forecast("forecast-30"),
            ),
            (
                "startup.finance.duplicates.browse",
                "View possible duplicates",
                Table::Duplicates,
            ),
        ] {
            if self.error && !kind.archived() {
                continue;
            }
            buttons = buttons.child(Button::new(id).label(label).on_activate(
                self.busy,
                cx.listener(move |this, _, _, cx| this.finance.open_table(kind, 0, cx)),
            ));
        }
        buttons
    }
    pub(super) fn open_forecast(
        &mut self, topic: &'static str, offset: usize, cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.example.is_none() && musebench_core::finance::ordinary_forecast::horizon(topic).is_some() {
            self.open_table(Table::Forecast(topic), offset, cx);
        }
    }
    pub(super) fn open_question_results(
        &mut self, topic: &'static str, cx: &mut Context<OrdinaryStartupView>,
    ) {
        let table = match topic {
            "recurring" => Table::Recurring,
            "duplicates" => Table::Duplicates,
            "balances" => Table::Accounts,
            "spending" => Table::Budgets("all"),
            _ => return,
        };
        self.open_table(table, 0, cx);
    }

    fn open_table(&mut self, kind: Table, offset: usize, cx: &mut Context<OrdinaryStartupView>) {
        self.open_table_with_archive_restart(kind,offset,false,cx);
    }

    fn open_table_with_archive_restart(&mut self, kind: Table, offset: usize, restart: bool, cx: &mut Context<OrdinaryStartupView>) {
        if restart && !may_restart_archive(self.table.as_ref(),kind,offset) { return; }
        let offset=if restart { 0 } else { offset };
        if self.busy || self.requires_reopen {
            return;
        }
        let revision = self
            .state
            .as_ref()
            .and_then(|state| state["revision"].as_i64());
        if !kind.archived() && revision.is_none() {
            return;
        }
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        let currency = self.currency.clone().unwrap_or_else(|| "USD".into());
        let month = self.month.clone();
        let generation = self.generation;
        // Keep each review on the same UTC reference day across pages and filters.
        let today = review_day(self.table.as_ref(), kind, &month, &currency)
            .unwrap_or_else(|| chrono::Utc::now().date_naive().to_string());
        let request_day = today.clone();

        self.busy = true;
        let task = cx.background_executor().spawn(async move {
            // The separate encrypted archive has its own read fence. It can
            // be browsed even if the active ledger has an unsupported schema.
            if restart { owner.reader().restart_archived_review(); }
            let result = match (kind, revision) {
                (Table::ArchivedSources, _) => owner.reader().archived_statement_sources(offset),
                (Table::ArchivedCurrencies, _) => owner.reader().archived_currency_page(None, offset),
                (Table::ArchivedCurrency(code), _) => owner.reader().archived_currency_page(Some(code), offset),
                (Table::ArchivedAccounts | Table::ArchivedTransactions, _) => owner
                    .reader()
                    .archived_statements(matches!(kind, Table::ArchivedTransactions), offset),
                (_, None) => Err(musebench_platform::ordinary_profile::FinancePublicationError::Stale),
                (Table::Accounts, Some(revision)) => owner.reader().account_page(revision, offset),
                (Table::Forecast(topic), Some(revision)) => owner.reader().report_page(
                    revision, &month, &currency, &request_day, topic, offset,
                ),
                (Table::Recurring | Table::Duplicates, Some(revision)) => owner.reader().report_page(
                    revision,
                    &month,
                    &currency,
                    &chrono::Utc::now().date_naive().to_string(),
                    if matches!(kind, Table::Recurring) {
                        "recurring"
                    } else {
                        "duplicates"
                    },
                    offset,
                ),
                (Table::Budgets(mode), Some(revision)) => owner.reader().filtered_budget_page(
                    revision,
                    &month,
                    &currency,
                    &request_day,
                    offset,
                    mode,
                ),
            };
            (
                owner,
                TablePage {
                    kind,
                    offset,
                    month,
                    currency,
                    today,
                    absent: matches!(&result, Ok(None)),
                    data: result.ok().flatten(),
                },
            )
        });
        cx.spawn(async move |this, cx| {
            let (owner, page) = task.await;
            let _ = this.update(cx, |this, cx| {
                let finance = &mut this.finance;
                if finance.generation != generation {
                    return;
                }
                finance.owner = Some(owner);
                finance.busy = false;
                finance.table = Some(page);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn display_money(value: &Value, currency: &str) -> Option<String> {
    OrdinaryCurrency::for_code(currency)?.format(value.as_i64()?, false, false)
}

fn display_time(value: &Value) -> Option<String> {
    let instant = chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(
        instant
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string(),
    )
}

fn bank_shortcuts_allowed(state: &Value, revision: i64, id: &str, name: &str) -> bool {
    !id.is_empty() && !name.is_empty()
        && state["revision"] == revision && state["savedProvider"] == true
        && state["readOnly"] != true && state["linkPending"] == false
        && state["linkUncertain"] == false
        && state["banks"].as_array().is_some_and(|banks| {
            let mut matches = banks.iter().filter(|bank| bank["id"] == id);
            matches.next().is_some_and(|bank| bank["institution"] == name)
                && matches.next().is_none()
        })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn finance_bank_shortcuts_require_current_unique_eligible_source() {
    let state = json!({"revision":7,"savedProvider":true,"linkPending":false,
        "linkUncertain":false,"banks":[{"id":"a","institution":"Bank"}]});
    assert!(bank_shortcuts_allowed(&state, 7, "a", "Bank"));
    assert!(!bank_shortcuts_allowed(&state, 8, "a", "Bank"));
    assert!(!bank_shortcuts_allowed(&state, 7, "b", "Bank"));
    assert!(!bank_shortcuts_allowed(&state, 7, "a", "Other"));
    for (key, value) in [
        ("readOnly", json!(true)), ("savedProvider", json!(false)),
        ("linkPending", json!(true)), ("linkUncertain", json!(true)),
        ("banks", json!([state["banks"][0], state["banks"][0]])),
    ] {
        let mut blocked = state.clone();
        blocked[key] = value;
        assert!(!bank_shortcuts_allowed(&blocked, 7, "a", "Bank"));
    }
}

// Account navigation is tied to the exact displayed page and saved revision.
// A delayed activation from an older page must not move the current review.
fn account_navigation(data: &Value, offset: usize, revision: i64) -> Option<(Option<usize>, Option<usize>)> {
    const SIZE: usize = 20;
    if data.get("revision")?.as_i64()? != revision
        || usize::try_from(data.get("offset")?.as_u64()?).ok()? != offset
        || offset % SIZE != 0
    {
        return None;
    }
    let (rows, total, end) = checked_table_page(data, offset)?;
    if (offset == total && total != 0) || rows.len() != SIZE.min(total - offset) {
        return None;
    }
    let next = if end < total { Some(end) } else { None };
    let advertised = data.get("nextOffset")?;
    match next {
        Some(n) if advertised.as_u64().and_then(|v| usize::try_from(v).ok()) == Some(n) => (),
        None if advertised.is_null() => (),
        _ => return None,
    }
    Some((offset.checked_sub(SIZE), next))
}

fn account_navigation_allowed(page: Option<&TablePage>, state: Option<&Value>,
    from: usize, revision: i64, destination: usize) -> bool
{
    let Some(page) = page.filter(|p| p.accounts() && p.offset == from) else { return false };
    if state.and_then(|s| s["revision"].as_i64()) != Some(revision) {
        return false;
    }
    page.data.as_ref().and_then(|data| account_navigation(data, from, revision))
        .is_some_and(|(previous, next)| previous == Some(destination) || next == Some(destination))
}

// A malformed page is unavailable, not evidence that a ledger is empty.
fn checked_table_page(data: &Value, offset: usize) -> Option<(&[Value], usize, usize)> {
    let rows = data.get("rows")?.as_array()?.as_slice();
    let total = usize::try_from(data.get("total")?.as_u64()?).ok()?;
    let end = offset.checked_add(rows.len())?;
    // Archive readers permit an empty page at the exact end of a list.
    if end > total {
        return None;
    }
    Some((rows, total, end))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_finance_table_page_rejects_invalid_metadata() {
    assert_eq!(checked_table_page(&json!({"rows":[],"total":0}), 0).map(|(_, t, e)| (t,e)), Some((0,0)));
    assert!(checked_table_page(&json!({"total":0}), 0).is_none());
    assert!(checked_table_page(&json!({"rows":[{}],"total":0}), 0).is_none());
    assert!(checked_table_page(&json!({"rows":[{}],"total":1}), usize::MAX).is_none());
    assert_eq!(checked_table_page(&json!({"rows":[{}],"total":3}), 2).map(|(_, t, e)| (t,e)), Some((3,3)));
    assert_eq!(checked_table_page(&json!({"rows":[],"total":20}), 20).map(|(_, t, e)| (t,e)), Some((20,20)));
    assert!(checked_table_page(&json!({"rows":[],"total":20}), 21).is_none());
}

impl TablePage {
    pub(super) fn shows_csv(&self, revision: i64, id: &str, name: &str) -> bool {
        self.accounts() && !id.is_empty() && self.data.as_ref().is_some_and(|data| {
            data["revision"] == revision && data["rows"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    let source = &row["source"];
                    source["source"] == "csv" && source["id"] == id && source["institution"] == name
                })
            })
        })
    }
    pub(super) fn accounts(&self) -> bool {
        self.kind == Table::Accounts
    }
    pub(super) fn budgets(&self) -> bool {
        matches!(self.kind, Table::Budgets(_))
    }
    pub(super) fn archived(&self) -> bool {
        self.kind.archived()
    }
    pub(super) fn render(&self, state: Option<&Value>, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Button::new("startup.finance.table.back")
                    .label("Back to Finance")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.finance.table = None;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                finance_text(
                    "startup.finance.table.heading",
                    Role::Heading,
                    self.kind.title(),
                )
                .text_lg(),
            );
        if self.archived() {
            panel = statements::header(panel, self.kind, self.data.as_ref(), cx);
            if self.absent {
                return panel.child(finance_text(
                    "startup.finance.statements.empty",
                    Role::Status,
                    "No archived bank statements have been imported into this profile.",
                ));
            }
            if self.data.is_none() {
                let kind=self.kind; let offset=self.offset;
                return panel.child(finance_text(
                    "startup.finance.statements.unavailable", Role::Status,
                    "The saved archive changed or could not be read. Start a new archive review to check the current saved snapshot.",
                )).child(Button::new("startup.finance.statements.restart")
                    .label("Start a new archive review")
                    .on_activate(false,cx.listener(move |this,_,_,cx| {
                        if may_restart_archive(this.finance.table.as_ref(),kind,offset) {
                            this.finance.open_table_with_archive_restart(kind,offset,true,cx);
                        }
                    })));
            }
        }
        let Some(data) = &self.data else {
            return panel.child(finance_text("startup.finance.table.status",Role::Group,"Details are unavailable for this saved ledger. Refresh Finance to check its current revision."));
        };
        let accounts = state.and_then(|s| s["accounts"].as_array()).map(Vec::as_slice).unwrap_or_default();
        if let Table::Forecast(topic) = self.kind {
            if state.is_none_or(|s| s["revision"] != data["revision"]) || data["topic"] != topic
                || data["currency"] != self.currency || data["month"] != self.month
            {
                return panel.child(finance_text("startup.finance.forecast.stale", Role::Status,
                    "Refresh Finance to calculate this calendar with the current records."));
            }
            return super::forecast::calendar(panel, data, accounts, false, cx);
        }
        if self.kind == Table::Recurring {
            panel = panel.child(Button::new("startup.finance.recurring.calendar")
                .label("View upcoming estimates")
                .on_activate(false, cx.listener(|this, _, _, cx| {
                    this.finance.open_forecast("forecast-30", 0, cx)
                })));
        }
        let Some((rows, total, end)) = checked_table_page(data, self.offset) else {
            return panel.child(finance_text("startup.finance.table.invalid", Role::Status,
                "This saved ledger page could not be verified. Refresh Finance before relying on it."));
        };
        let account_links = if self.accounts() {
            let revision = state.and_then(|s| s["revision"].as_i64());
            let links = revision.and_then(|r| account_navigation(data, self.offset, r).map(|links| (r, links)));
            let Some(links) = links else {
                return panel.child(finance_text("startup.finance.accounts.stale", Role::Status,
                    "These account details changed or could not be verified. Refresh Finance before reviewing them."));
            };
            Some(links)
        } else {
            None
        };
        if let Some(scope) = match self.kind {
            Table::Recurring => Some(format!(
                "{} · Estimates use at least three similar posted charges on one account across all available dates. Upcoming dates and amounts can change.",
                self.currency)),
            Table::Duplicates => Some(format!(
                "{} · {} · Same account, merchant, date and amount. Check your statement before assuming a billing error.",
                self.month, self.currency)),
            Table::Accounts => Some("Balances reflect the last saved snapshot. CSV imports do not provide balances. Linking an institution twice can count the same account twice.".to_owned()),
            _ => None,
        } {
            panel = panel.child(finance_text("startup.finance.table.scope", Role::Group, scope));
        }
        if rows.is_empty() && !self.budgets() {
            return panel.child(finance_text(
                "startup.finance.table.status",
                Role::Group,
                match self.kind {
                    Table::Accounts => "No imported accounts or sources.",
                    Table::ArchivedSources => "No saved institutions in this archive.",
                    Table::ArchivedAccounts => "No saved account balances in this archive.",
                    Table::ArchivedTransactions => "No saved transactions in this archive.",
                    Table::ArchivedCurrencies => "No saved balances or transactions in this archive.",
                    Table::ArchivedCurrency(_) => "No saved transactions in this currency.",
                    Table::Budgets(_) => "No category spending or saved targets in this currency.",
                    Table::Forecast(_) => "No estimates in this period.",
                    Table::Recurring | Table::Duplicates => data["answer"]
                        .as_str()
                        .unwrap_or("No matching transactions."),
                },
            ));
        }
        match self.kind {
            Table::Forecast(_) => return panel,
            Table::ArchivedSources | Table::ArchivedAccounts | Table::ArchivedTransactions
            | Table::ArchivedCurrencies | Table::ArchivedCurrency(_) => {
                panel = statements::rows(panel, rows, self.kind, cx)
            }
            Table::Accounts => {
                let mut last_institution = None;
                for (i, row) in rows.iter().enumerate() {
                    let source = &row["source"];
                    let account = &row["account"];
                    if last_institution != source["id"].as_str() {
                        last_institution = source["id"].as_str();
                        let sync = display_time(&source["lastSync"])
                            .map_or_else(|| "No sync time saved".into(), |v| format!("Last synced {v}"));
                        panel = panel.child(finance_text(
                            format!("startup.finance.accounts.source.{i}"),
                            Role::Heading,
                            format!(
                                "{} · {} · {sync}",
                                source["institution"].as_str().unwrap_or(""),
                                if source["source"] == "csv" {
                                    "CSV import"
                                } else {
                                    source["status"].as_str().unwrap_or("Saved account")
                                }
                            ),
                        ));
                        if let (Some(revision), Some(id), Some(name)) = (
                            data["revision"].as_i64(), source["id"].as_str(), source["institution"].as_str(),
                        ) {
                            if source["source"] == "plaid" && state.is_some_and(|s| {
                                bank_shortcuts_allowed(s, revision, id, name)
                            }) {
                                let mut actions = div().flex().flex_wrap().gap_2();
                                for (key, label, action) in [
                                    ("reconnect", "Review reconnection", FinanceBankAction::Reconnect(id.into())),
                                    ("disconnect", "Review disconnection", FinanceBankAction::Disconnect(id.into())),
                                ] {
                                    let id = id.to_owned();
                                    let name = name.to_owned();
                                    let offset = self.offset;
                                    actions = actions.child(
                                        Button::new(SharedString::from(format!("startup.finance.accounts.bank.{key}.{i}")))
                                            .label(format!("{label} · {name}"))
                                            .on_activate(false, cx.listener(move |this, _, _, cx| {
                                                let finance = &mut this.finance;
                                                let current = finance.table.as_ref()
                                                    .filter(|page| page.accounts() && page.offset == offset)
                                                    .and_then(|page| page.data.as_ref())
                                                    .is_some_and(|data| {
                                                        let source = &data["rows"][i]["source"];
                                                        data["revision"] == revision && source["source"] == "plaid"
                                                            && source["id"] == id && source["institution"] == name
                                                    });
                                                if current && !finance.activity.opened() && !finance.csv.overlay()
                                                    && !finance.sources.active_review() && !finance.correction.active()
                                                    && finance.state.as_ref().is_some_and(|s| {
                                                        bank_shortcuts_allowed(s, revision, &id, &name)
                                                    })
                                                {
                                                    finance.review_bank(action.clone(), cx);
                                                }
                                            })),
                                    );
                                }
                                panel = panel.child(actions);
                            }
                            if source["source"] == "csv" && state.is_some_and(|s| {
                                s["revision"] == revision && s["readOnly"] != true && s["linkPending"] != true
                            }) {
                                let id = id.to_owned();
                                let name = name.to_owned();
                                panel = panel.child(
                                    Button::new(SharedString::from(format!("startup.finance.accounts.disconnect.{i}")))
                                        .label(format!("Disconnect CSV import · {name}"))
                                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                                            this.finance.review_csv_source(revision, &id, &name, cx);
                                        })),
                                );
                            }
                        }
                    }
                    let label = if account.is_null() {
                        "No accounts for this source.".to_owned()
                    } else {
                        let currency = account["currency"].as_str().unwrap_or("");
                        let mut label = account["name"].as_str().unwrap_or("").to_owned();
                        if let Some(mask) = account["mask"].as_str().filter(|s| !s.is_empty()) {
                            label.push_str(&format!(" ··{mask}"));
                        }
                        let balance = display_money(&account["balanceMinor"], currency)
                            .unwrap_or_else(|| "Balance unknown".into());
                        label.push_str(&format!(
                            " · {} · {currency} · {balance}",
                            account["type"].as_str().unwrap_or("")
                        ));
                        if let Some(at) = display_time(&account["balanceAt"]) {
                            label.push_str(&format!(" as of {at}"));
                        }
                        label
                    };
                    panel = panel.child(finance_text(
                        format!("startup.finance.accounts.detail.{i}"),
                        Role::Group,
                        label,
                    ));
                    if let Some(id) = account["id"].as_str() {
                        let id = id.to_owned();
                        panel = panel.child(
                            Button::new(SharedString::from(format!(
                                "startup.finance.accounts.review.{i}"
                            )))
                            .label("Review account transactions · All currencies")
                            .on_activate(
                                false,
                                cx.listener(move |this, _, w, cx| {
                                    this.finance.open_scoped_activity(
                                        false,
                                        String::new(),
                                        id.clone(),
                                        None,
                                        w,
                                        cx,
                                    );
                                }),
                            ),
                        );
                    }
                }
            }
            Table::Recurring | Table::Duplicates => {
                for (i, line) in data["answer"].as_str().unwrap_or("").lines().enumerate() {
                    let mut label = line.to_owned();
                    if let Some(row) = rows.get(i) {
                        if let Some(account) = row["accountId"].as_str() {
                            let name = super::forecast::account_name(accounts, account);
                            label.push_str(&format!(" · {name}"));
                        }
                        if let Some(change) = row["change"].as_i64().filter(|&v| v != 0) {
                            if let Some(amount) = OrdinaryCurrency::for_code(&self.currency)
                                .and_then(|currency| currency.format(change.abs(), false, false))
                            {
                                let trend = if change > 0 { "Up" } else { "Down" };
                                label.push_str(&format!(" · {trend} {amount} from the previous charge"));
                            }
                        }
                    }
                    panel = panel.child(finance_text(
                        format!("startup.finance.report.row.{i}"),
                        Role::Group,
                        label,
                    ));
                    let Some(row) = rows.get(i) else {
                        continue;
                    };
                    let Some(id) = row["accountId"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let id = id.to_owned();
                    let code = self.currency.clone();
                    let duplicates = self.kind == Table::Duplicates;
                    let focus = if duplicates {
                        json!({"kind":"duplicate","merchant":row["merchant"],"date":row["date"],"amountMinor":row["amountMinor"]})
                    } else {
                        json!({"kind":"recurring","merchant":row["merchant"]})
                    };
                    panel = panel.child(
                        Button::new(SharedString::from(format!(
                            "startup.finance.report.review.{i}"
                        )))
                        .label(if duplicates {
                            "Compare matching charges"
                        } else {
                            "Review charge history"
                        })
                        .on_activate(
                            false,
                            cx.listener(move |this, _, w, cx| {
                                this.finance.open_scoped_activity(
                                    duplicates,
                                    code.clone(),
                                    id.clone(),
                                    Some(focus.clone()),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                    );
                }
            }
            Table::Budgets(mode) => {
                if state.is_none_or(|s| s["revision"] != data["revision"])
                    || data["currency"] != self.currency || data["month"] != self.month
                    || data["budgetFilter"] != mode
                {
                    return panel.child(finance_text("startup.finance.budgets.stale", Role::Status,
                        "Refresh Finance to review the current monthly budgets."));
                }
                panel = panel.child(finance_text(
                    "startup.finance.budgets.scope",
                    Role::Group,
                    format!("{} · {} · Monthly targets include posted expenses and refunds. Transfers and pending charges are excluded.", self.month, self.currency),
                ));
                let summary = &data["summary"];
                let all = data["allCategories"].as_u64().unwrap_or_default();
                if let Some(targets) = summary["targets"].as_u64() {
                    let money = |key: &str| summary[key].as_str().unwrap_or("Unavailable");
                    let over = summary["overCount"].as_u64().unwrap_or_default();
                    let mut text = format!("All categories this month · {targets} of {all} have targets");
                    if targets > 0 {
                        text.push_str(&format!(" · Spent {} against {}", money("targeted"), money("limits")));
                        if over > 0 {
                            text.push_str(&format!(" · Over target in {over} {} by {}",
                                if over == 1 { "category" } else { "categories" }, money("over")));
                        }
                        if over < targets {
                            text.push_str(&format!(" · {} remaining in categories within budget", money("remaining")));
                        }
                    }
                    if targets < all {
                        text.push_str(&format!(" · Spent without a target {}", money("untargeted")));
                    }
                    panel = panel.child(finance_text("startup.finance.budgets.totals", Role::Group, text));
                    let mut filters = div().flex().flex_wrap().gap_2();
                    for (key, label, count) in [
                        ("all", "All categories", all),
                        ("over", "Over target", over),
                        ("within", "At or below target", targets.saturating_sub(over)),
                        ("untargeted", "Without targets", all.saturating_sub(targets)),
                    ] {
                        let title = format!("{label} ({count})");
                        if key == mode {
                            panel = panel.child(finance_text(
                                "startup.finance.budgets.filter.current", Role::Status,
                                format!("Showing {title}"),
                            ));
                        }
                        filters = filters.child(
                            Button::new(SharedString::from(format!("startup.finance.budgets.filter.{key}")))
                                .label(title)
                                .on_activate(key == mode || count == 0, cx.listener(move |this, _, _, cx| {
                                    if this.finance.table.as_ref().is_some_and(|page| page.kind == Table::Budgets(mode)) {
                                        this.finance.open_table(Table::Budgets(key), 0, cx);
                                    }
                                })),
                        );
                    }
                    panel = panel.child(filters);
                }
                if rows.is_empty() {
                    return panel.child(finance_text(
                        "startup.finance.table.status", Role::Status,
                        if all == 0 { "No category spending or saved targets in this currency." }
                        else { "No categories match this filter." },
                    ));
                }
                for (i, row) in rows.iter().enumerate() {
                    let category = row["category"].as_str().unwrap_or("");
                    let spent = display_money(&row["spentMinor"], &self.currency)
                        .unwrap_or_else(|| "Unavailable".into());
                    // Original WorkFinance treats a present null target as zero for its display.
                    let target = if row["targetPresent"] == true && row["targetMinor"].is_null() {
                        display_money(&serde_json::json!(0), &self.currency)
                    } else {
                        display_money(&row["targetMinor"], &self.currency)
                    };
                    let mut label = format!(
                        "{category} · {spent} spent · target {}",
                        target.as_deref().unwrap_or("none")
                    );
                    if let Some(over) = display_money(&row["overageMinor"], &self.currency) {
                        label.push_str(&format!(" · {over} over target"));
                    } else if let (true, Some(spent), Some(currency)) = (
                        row["targetPresent"] == true,
                        row["spentMinor"].as_i64(),
                        OrdinaryCurrency::for_code(&self.currency),
                    ) {
                        let limit = row["targetMinor"].as_i64().unwrap_or(0);
                        let remaining = currency.format_total(i128::from(limit) - i128::from(spent));
                        label.push_str(&format!(" · {remaining} remaining"));
                    }
                    let mut line = finance_text(
                        format!("startup.finance.budgets.row.{i}"),
                        Role::Group,
                        label,
                    )
                    .flex()
                    .flex_col()
                    .gap_1();
                    if row["targetPresent"] == true {
                        let spent = row["spentMinor"].as_i64().unwrap_or(0).max(0);
                        let limit = row["targetMinor"].as_i64().unwrap_or(0);
                        let share = if limit > 0 {
                            (spent as f64 / limit as f64).min(1.0) as f32
                        } else if spent > 0 {
                            1.0
                        } else {
                            0.0
                        };
                        let color = if row["overageMinor"].is_i64() {
                            0xb44738
                        } else {
                            0x5576d8
                        };
                        line = line.child(
                            div()
                                .w_full()
                                .max_w(px(320.))
                                .h(px(5.))
                                .bg(rgb(0xc7cbd1))
                                .child(div().w(relative(share)).h_full().bg(rgb(color))),
                        );
                    }
                    let name = category.to_owned();
                    let present = row["targetPresent"] == true;
                    let target = row["targetMinor"].as_i64().filter(|_| present);
                    let code = self.currency.clone();
                    let focus = json!({"kind":"category","category":category});
                    if present && (target.is_some() || row["targetMinor"].is_null()) {
                        let removal_name = name.clone();
                        let expected = row.clone();
                        let page_kind = self.kind;
                        let page_offset = self.offset;
                        let scope = self.data.as_ref().and_then(|data| {
                            Some((data["revision"].as_i64()?, self.month.clone(), self.currency.clone()))
                        });
                        line = line.child(Button::new(("startup.finance.budgets.remove", i))
                            .label("Review removing target")
                            .on_activate(state.is_none_or(|s| s["readOnly"] == true)
                                || scope.is_none() || removal_name.is_empty()
                                || removal_name.encode_utf16().count() > 80,
                                cx.listener(move |this, _, w, cx| {
                                    let finance = &mut this.finance;
                                    if scope.is_none() || finance.report_scope() != scope || !finance.table.as_ref().is_some_and(|page|
                                        page.kind == page_kind && page.offset == page_offset
                                            && page.data.as_ref().is_some_and(|data| data["rows"].as_array()
                                                .is_some_and(|rows| rows.iter().any(|row| row == &expected))))
                                    { return; }
                                    finance.review_budget_removal(removal_name.clone(), target, w, cx);
                                })));
                    }
                    panel = panel.child(line).child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "startup.finance.budgets.change.{i}"
                                )))
                                .label(if present {
                                    "Edit target"
                                } else {
                                    "Set target"
                                })
                                .on_activate(
                                    state.is_some_and(|s| s["readOnly"] == true)
                                        || name.is_empty() || name.encode_utf16().count() > 80,
                                    cx.listener(move |this, _, w, cx| {
                                        this.finance.edit_budget(name.clone(), target, w, cx);
                                    }),
                                ),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "startup.finance.budgets.review.{i}"
                                )))
                                .label("View spending")
                                .on_activate(
                                    false,
                                    cx.listener(move |this, _, w, cx| {
                                        this.finance.open_scoped_activity(
                                            true,
                                            code.clone(),
                                            String::new(),
                                            Some(focus.clone()),
                                            w,
                                            cx,
                                        );
                                    }),
                                ),
                            ),
                    );
                }
            }
        }
        let kind = self.kind;
        let previous = self.offset.saturating_sub(kind.size());
        let from = self.offset;
        let previous_enabled = account_links.map_or(from != 0, |(_, (p, _))| p.is_some());
        let next_enabled = account_links.map_or(end < total, |(_, (_, n))| n.is_some());
        panel.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("startup.finance.table.prev")
                        .label("Previous page")
                        .on_activate(
                            !previous_enabled,
                            cx.listener(move |this, _, _, cx| {
                                let finance = &mut this.finance;
                                if is_current_table(finance.table.as_ref(), kind, from) &&
                                    account_links.is_none_or(|(revision, _)| account_navigation_allowed(
                                    finance.table.as_ref(), finance.state.as_ref(), from, revision, previous))
                                {
                                    finance.open_table(kind, previous, cx);
                                }
                            }),
                        ),
                )
                .child(finance_text(
                    "startup.finance.table.range",
                    Role::Group,
                    format!("{}–{end} of {total}", self.offset + 1),
                ))
                .child(
                    Button::new("startup.finance.table.next")
                        .label("Next page")
                        .on_activate(
                            !next_enabled,
                            cx.listener(move |this, _, _, cx| {
                                let finance = &mut this.finance;
                                if is_current_table(finance.table.as_ref(), kind, from) &&
                                    account_links.is_none_or(|(revision, _)| account_navigation_allowed(
                                    finance.table.as_ref(), finance.state.as_ref(), from, revision, end))
                                {
                                    finance.open_table(kind, end, cx);
                                }
                            }),
                        ),
                ),
        )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_restart_requires_the_exact_unavailable_archive_page() {
    let page=TablePage { kind:Table::ArchivedAccounts, offset:20, currency:"USD".into(), month:"2026-01".into(), today:"2026-01-31".into(), data:None, absent:false };
    assert!(may_restart_archive(Some(&page),Table::ArchivedAccounts,20));
    assert!(!may_restart_archive(Some(&page),Table::ArchivedAccounts,0));
    assert!(!may_restart_archive(Some(&page),Table::ArchivedTransactions,20));
    assert!(!may_restart_archive(Some(&page),Table::Accounts,20));
    assert!(!may_restart_archive(None,Table::ArchivedAccounts,20));
    let absent=TablePage { absent:true, ..page };
    assert!(!may_restart_archive(Some(&absent),Table::ArchivedAccounts,20));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn account_navigation_preserves_revision_and_rejects_delayed_page_actions() {
    fn page(offset: usize) -> TablePage {
        let end = (offset + 20).min(43);
        TablePage {
            kind: Table::Accounts, offset, currency: "USD".into(), month: "2026-01".into(), today:"2026-01-31".into(),
            data: Some(json!({"revision": 7, "offset": offset, "total": 43,
                "nextOffset": (end < 43).then_some(end),
                "rows": (offset..end).map(|i| json!({"source":{"id":format!("s{i}")},
                    "account":{"id":format!("a{i}")}})).collect::<Vec<_>>() })),
            absent: false,
        }
    }
    let state = json!({"revision":7});
    for (offset, previous, next) in [(0,None,Some(20)), (20,Some(0),Some(40)), (40,Some(20),None)] {
        let current = page(offset);
        let data = current.data.as_ref().unwrap();
        assert_eq!(account_navigation(data, offset, 7), Some((previous, next)));
        for dest in [previous, next].into_iter().flatten() {
            assert!(account_navigation_allowed(Some(&current), Some(&state), offset, 7, dest));
            assert!(!account_navigation_allowed(Some(&current), Some(&json!({"revision":8})), offset, 7, dest));
        }
        let first = data["rows"][0]["account"]["id"].as_str().unwrap().to_owned();
        assert_eq!(first, format!("a{offset}"));
    }
    let middle = page(20);
    assert!(!account_navigation_allowed(Some(&middle), Some(&state), 0, 7, 20));
    assert!(!account_navigation_allowed(Some(&middle), Some(&state), 20, 7, 21));
    let mut malformed = middle.data.unwrap();
    malformed["nextOffset"] = json!(41);
    assert!(account_navigation(&malformed, 20, 7).is_none());
    malformed["nextOffset"] = json!(40);
    malformed["rows"].as_array_mut().unwrap().pop();
    assert!(account_navigation(&malformed, 20, 7).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn budget_navigation_keeps_reference_day_and_rejects_stale_page_actions() {
    let page = TablePage {
        kind: Table::Budgets("over"), offset: 50, currency: "USD".into(),
        month: "2026-01".into(), today: "2026-01-31".into(), data: None, absent: false,
    };
    assert_eq!(review_day(Some(&page), Table::Budgets("over"), "2026-01", "USD").as_deref(), Some("2026-01-31"));
    assert_eq!(review_day(Some(&page), Table::Budgets("within"), "2026-01", "USD").as_deref(), Some("2026-01-31"));
    assert!(review_day(Some(&page), Table::Budgets("all"), "2026-02", "USD").is_none());
    assert!(review_day(Some(&page), Table::Budgets("all"), "2026-01", "EUR").is_none());
    assert!(review_day(Some(&page), Table::Forecast("forecast-30"), "2026-01", "USD").is_none());
    assert!(is_current_table(Some(&page), Table::Budgets("over"), 50));
    assert!(!is_current_table(Some(&page), Table::Budgets("over"), 0));
    assert!(!is_current_table(Some(&page), Table::Budgets("within"), 50));
}
