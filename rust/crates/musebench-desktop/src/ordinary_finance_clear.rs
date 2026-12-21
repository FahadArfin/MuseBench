//! Explicit whole-CSV review; the original source owns the one-use clear grant.
use super::*;

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Review {
    review_id: String,
    selection: String,
    revision: u64,
    source_count: usize,
    account_count: usize,
    transaction_count: usize,
    budget_count: usize,
}

#[derive(Default)]
pub(super) struct ClearUi {
    review: Option<Review>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Counts {
    source_count: usize,
    account_count: usize,
    transaction_count: usize,
    budget_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cleared {
    review_id: String,
    selection: String,
    revision: u64,
    cleared: Counts,
    source_count: usize,
    account_count: usize,
    transaction_count: usize,
    budget_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cancelled {
    review_id: String,
    revision: u64,
    cancelled: bool,
}

impl Review {
    fn valid(&self) -> bool {
        self.review_id.len() == 36
            && self.review_id.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
                }
            })
            && self.selection == "all-local-csv-finance"
            && self.revision < 9_007_199_254_740_991
            && self.source_count <= 16
            && self.account_count <= 100
            && self.transaction_count <= 25_000
            && self.budget_count <= 100
    }
    fn confirms(&self, value: &Cleared) -> bool {
        value.review_id == self.review_id
            && value.selection == self.selection
            && self.revision.checked_add(1) == Some(value.revision)
            && value.cleared.source_count == self.source_count
            && value.cleared.account_count == self.account_count
            && value.cleared.transaction_count == self.transaction_count
            && value.cleared.budget_count == self.budget_count
            && value.source_count == 0
            && value.account_count == 0
            && value.transaction_count == 0
            && value.budget_count == 0
    }
}

impl FinanceUi {
    pub(super) fn show_clear_review(
        &mut self,
        revision: u64,
        edit: u64,
        filter_epoch: u64,
        result: Result<Value, HostError>,
    ) {
        self.clear.review = None;
        if self.edit != edit || self.filter_epoch != filter_epoch {
            self.message = "Finance view changed. Review clear local data again.".into();
            return;
        }
        let review = result
            .ok()
            .and_then(|v| serde_json::from_value::<Review>(v).ok())
            .filter(|r| {
                r.valid()
                    && r.revision == revision
                    && self.state.as_ref().is_some_and(|s| {
                        s.revision == revision
                            && s.accounts.len() == r.account_count
                            && s.transaction_count == r.transaction_count
                    })
            });
        self.message = if review.is_some() {
            String::new()
        } else {
            "Clear review is unavailable or Finance changed. Reload Finance. Only known local CSV data can be cleared.".into()
        };
        self.clear.review = review;
    }

    pub(super) fn finish_clear(&mut self, review: Review, result: Result<Value, HostError>) {
        self.clear.review = None;
        self.sources = sources::SourceUi::default();
        self.preview = None;
        self.portable_preview = None;
        self.overview.changed();
        self.budget.invalidate_review();
        self.filter_changed();
        let receipt = result.and_then(|v| {
            serde_json::from_value::<Cleared>(v).map_err(|_| HostError::UnknownOutcome)
        });
        match receipt {
            Ok(value) if review.confirms(&value) => {
                self.state = None;
                self.filter_account.clear();
                self.message = format!(
                    "Cleared {} imported sources, {} accounts, {} transactions and {} budgets. Reload Finance to see the empty protected store.",
                    review.source_count,
                    review.account_count,
                    review.transaction_count,
                    review.budget_count
                );
            }
            Err(HostError::Rejected | HostError::Stale | HostError::Conflict) => {
                self.message = "Clear was rejected or Finance changed. Review local data again; nothing is retried automatically.".into();
            }
            _ => {
                self.unknown = true;
                self.state = None;
                self.message = "Clear could not be confirmed. Reopen Finance to inspect saved data before any retry.".into();
            }
        }
    }

    pub(super) fn finish_clear_cancel(&mut self, review: Review, result: Result<Value, HostError>) {
        self.clear.review = None;
        let confirmed = result
            .ok()
            .and_then(|v| serde_json::from_value::<Cancelled>(v).ok())
            .is_some_and(|v| {
                v.cancelled && v.review_id == review.review_id && v.revision == review.revision
            });
        self.message = if confirmed {
            "Kept local Finance data. The clear review is closed.".into()
        } else {
            "Clear review closed locally. Read Finance again before requesting a new clear review."
                .into()
        };
    }
}

impl OrdinaryCodeView {
    pub(super) fn finance_clear_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy =
            self.closing || self.actor_stopped || self.finance.busy() || self.finance.unknown;
        panel = panel.child(
            Button::new("ordinary.finance.clear.review")
                .label("Review clear local finance data")
                .disabled(busy || self.finance.state.is_none())
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(state) = &this.finance.state {
                        let revision = state.revision;
                        let purpose = Purpose::ClearReview(
                            revision,
                            this.finance.edit,
                            this.finance.filter_epoch,
                        );
                        this.finance.start(
                            &this.actor,
                            json!({"operation":"clearReview","revision":revision}),
                            purpose,
                        );
                        cx.notify();
                    }
                })),
        );
        let Some(review) = self.finance.clear.review.clone() else {
            return panel;
        };
        let counts = format!(
            "Clear all local CSV Finance data in this profile? This removes {} sources, {} accounts, {} transactions and {} budgets, across all filters and currencies. The original Finance service also resets its local client identifier. This cannot be undone here.",
            review.source_count,
            review.account_count,
            review.transaction_count,
            review.budget_count
        );
        let cancel = review.clone();
        panel.child(div().id("ordinary.finance.clear.counts").role(Role::Status).aria_label(counts.clone()).child(counts))
            .child(Button::new("ordinary.finance.clear.cancel").label("Keep local finance data").disabled(busy)
                .on_click(cx.listener(move|this,_,_,cx| {
                    if this.finance.clear.review.as_ref() == Some(&cancel) {
                        this.finance.clear.review=None;
                        this.finance.start(&this.actor,json!({"operation":"clearCancel","reviewId":cancel.review_id,"revision":cancel.revision}),Purpose::ClearCancel(cancel.clone()));
                        cx.notify();
                    }
                })))
            .child(Button::new("ordinary.finance.clear.confirm").label("Confirm clear local finance data").disabled(busy)
                .on_click(cx.listener(move|this,_,_,cx| {
                    if this.finance.clear.review.as_ref() == Some(&review) && this.finance.state.as_ref().is_some_and(|s|s.revision==review.revision) {
                        this.finance.clear.review=None;
                        this.finance.start(&this.actor,json!({"operation":"clearLocal","reviewId":review.review_id,"selection":review.selection,"revision":review.revision,"sourceCount":review.source_count,"accountCount":review.account_count,"transactionCount":review.transaction_count,"budgetCount":review.budget_count}),Purpose::ClearLocal(review.clone()));
                        cx.notify();
                    }
                })))
    }
}
