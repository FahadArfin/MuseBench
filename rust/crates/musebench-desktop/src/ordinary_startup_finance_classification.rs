//! A local statement correction is always reviewed against the active ledger.
use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use musebench_platform::ordinary_profile::FinancePublicationError;
use serde_json::Value;
use std::collections::BTreeSet;

struct Form {
    row: Value,
    account: String,
    revision: i64,
    category: Entity<InputState>,
    flow: String,
    batch: bool,
    omitted: BTreeSet<usize>,
    review: Option<Value>,
    _changed: Subscription,
}

fn position(row: &Value) -> Option<usize> {
    usize::try_from(row["position"].as_u64()?).ok()
}

fn reviewed_selection(review: &Value, omitted: &BTreeSet<usize>) -> bool {
    review["omittedRows"].as_array().is_some_and(|rows| {
        rows.len() == omitted.len()
            && rows
                .iter()
                .all(|r| position(r).is_some_and(|n| omitted.contains(&n)))
    })
}

#[derive(Default)]
pub(super) struct Correction {
    form: Option<Form>,
    receipt: Option<Value>,
    undo_available: bool,
    undo_open: bool,
    message: String,
    message_dismissible: bool,
}

impl Correction {
    pub(super) fn active(&self) -> bool {
        self.form.is_some() || self.undo_open
    }

    fn invalidate(&mut self) {
        if let Some(form) = &mut self.form {
            form.review = None;
        }
        self.message.clear();
        self.message_dismissible = false;
    }
}

fn impact(review: &Value, side: &str) -> String {
    let value = &review[side];
    let field = |key: &str| value[key].as_str().unwrap_or("Unavailable");
    format!(
        "Spending {} · Income {} · Cash flow {}",
        field("spending"),
        field("income"),
        field("cashFlow")
    )
}

impl FinanceBrowse {
    pub(super) fn start_classification(
        &mut self,
        row: Value,
        account: String,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy
            || self.requires_reopen
            || self.correction.active()
            || self.example.is_some()
            || self.read_only()
            || self.activity.archived()
        {
            return;
        }
        let Some(revision) = self.state.as_ref().and_then(|s| s["revision"].as_i64()) else {
            return;
        };
        let Some(flow) = row["flow"].as_str().map(str::to_owned) else {
            return;
        };
        let Some(old) = row["category"].as_str() else {
            return;
        };
        let category = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Category")
                .validate(|value, _| value.encode_utf16().count() <= 80)
        });
        category.update(cx, |field, cx| field.set_value(old.to_owned(), w, cx));
        let changed = cx.subscribe_in(&category, w, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.finance.correction.invalidate();
                cx.notify();
            }
        });
        if !self.correction.undo_available {
            self.correction.receipt = None;
        }
        self.correction.message.clear();
        self.correction.form = Some(Form {
            row,
            account,
            revision,
            category,
            flow,
            batch: false,
            omitted: BTreeSet::new(),
            review: None,
            _changed: changed,
        });
        cx.notify();
    }

    fn close_correction(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy {
            return;
        }
        if let Some(owner) = &mut self.owner {
            owner.discard_classification();
        }
        self.correction.form = None;
        self.correction.undo_open = false;
        self.correction.message.clear();
        cx.notify();
    }

    fn preview_correction(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.example.is_some() {
            return;
        }
        let Some(form) = self.correction.form.as_ref() else {
            return;
        };
        if form
            .category
            .update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let revision = form.revision;
        if self
            .state
            .as_ref()
            .is_none_or(|s| s["revision"] != revision)
        {
            return;
        }
        let row = form.row.clone();
        let category = form.category.read(cx).value().to_string();
        let flow = form.flow.clone();
        let batch = form.batch;
        let omitted = form.omitted.clone();
        if category.is_empty()
            || category.trim() != category
            || category.chars().any(char::is_control)
        {
            self.correction.message = "Enter a category without extra spaces at either end.".into();
            self.correction.message_dismissible = true;
            cx.notify();
            return;
        }
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.correction.invalidate();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = if omitted.is_empty() {
                owner.review_classification(revision, &row, &category, &flow, batch)
            } else {
                owner.review_classification_excluding(
                    revision, &row, &category, &flow, batch, &omitted,
                )
            };
            (owner, result, category, flow, omitted)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result, category, flow, omitted) = task.await;
            let _ = this.update(cx, |this, cx| {
                let f = &mut this.finance;
                if generation != f.generation { return; }
                f.owner = Some(owner);
                f.busy = false;
                let Some(form) = f.correction.form.as_mut() else { return };
                let current = form.revision == revision && form.flow == flow && form.batch == batch
                    && form.omitted == omitted
                    && form.category.read(cx).value().to_string() == category;
                match result {
                    Err(FinancePublicationError::Unknown) => {
                        f.requires_reopen = true;
                        f.state = None;
                        f.overview = None;
                    }
                    _ if !current => {
                        f.correction.message = "The correction changed. Review it again.".into();
                        f.correction.message_dismissible = true;
                    }
                    Ok(Some(review)) => form.review = Some(review),
                    Ok(None) => {
                        f.correction.message = "More than 50 entries match, exceeding the batch review limit. Choose just this transaction and repeat for the other entries you want to change.".into();
                        f.correction.message_dismissible = true;
                    }
                    Err(FinancePublicationError::Stale) => {
                        f.correction.message = "The saved records changed. Return to Finance and refresh.".into();
                        f.correction.message_dismissible = false;
                    }
                    Err(_) => {
                        f.correction.message = "This correction could not be verified. Check the category and transaction type.".into();
                        f.correction.message_dismissible = true;
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_correction(
        &mut self,
        expected: &str,
        undo: bool,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy
            || self.requires_reopen
            || self.example.is_some()
            || undo != self.correction.undo_open
            || undo && !self.correction.undo_available
        {
            return;
        }
        let Some(revision) = self.state.as_ref().and_then(|s| s["revision"].as_i64()) else {
            return;
        };
        let review = if undo {
            self.correction.receipt.as_ref()
        } else {
            let Some(form) = self.correction.form.as_ref() else {
                return;
            };
            if form
                .category
                .update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
            {
                return;
            }
            form.review.as_ref().filter(|review| {
                review["category"] == form.category.read(cx).value().to_string()
                    && review["batch"] == form.batch
                    && review["flow"] == form.flow
                    && reviewed_selection(review, &form.omitted)
                    && form.revision == revision
            })
        };
        let Some(review) = review
            .filter(|r| r["reviewId"] == expected && r["revision"] == revision)
            .cloned()
        else {
            return;
        };
        self.discard_import_review();
        self.sources.reset_reviews();
        self.cancel_bank_review();
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.writing = true;
        self.correction.message.clear();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.apply_classification(&review, undo);
            (owner, result)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                let f = &mut this.finance;
                if generation != f.generation { return; }
                f.owner = Some(owner);
                f.busy = false;
                f.writing = false;
                match result {
                    Ok(receipt) => {
                        f.correction = Correction {
                            receipt: Some(receipt), undo_available: !undo, ..Default::default()
                        };
                        if undo {
                            f.correction.message = "Restored the original category and type.".into();
                        }
                        f.request(cx);
                    }
                    Err(FinancePublicationError::Unknown) => {
                        f.requires_reopen = true;
                        f.state = None;
                        f.overview = None;
                        f.correction = Default::default();
                    }
                    Err(_) if undo => {
                        f.correction.undo_open = false;
                        f.correction.undo_available = false;
                        f.correction.message = "Could not undo the correction. Refresh Finance to check the saved entries.".into();
                        f.correction.message_dismissible = false;
                    }
                    Err(_) => {
                        f.correction.invalidate();
                        f.correction.message = "This review expired or the records changed. Check Finance and review again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn correction_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let undo = self.correction.undo_open;
        let mut panel = div().flex().flex_col().gap_2().child(
            finance_text(
                "startup.finance.correct.title",
                Role::Heading,
                if undo {
                    "Undo imported transaction changes"
                } else {
                    "Correct imported transactions"
                },
            )
            .text_lg(),
        );
        if self.busy {
            return panel.child(finance_text(
                "startup.finance.correct.working",
                Role::Status,
                if self.writing {
                    "Saving and checking the encrypted record…"
                } else {
                    "Checking the matching entries…"
                },
            ));
        }
        panel = panel.child(
            Button::new("startup.finance.correct.cancel")
                .label(if undo {
                    "Keep changes"
                } else {
                    "Cancel correction"
                })
                .on_activate(
                    false,
                    cx.listener(|this, _, _, cx| this.finance.close_correction(cx)),
                ),
        );
        if !self.correction.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.correct.message",
                &self.correction.message, self.correction.message_dismissible, |f| &mut f.correction.message, cx,
            ));
        }
        if undo {
            if let Some(receipt) = &self.correction.receipt {
                panel = self.correction_review(panel, receipt, true, cx);
            }
            return panel;
        }
        let Some(form) = &self.correction.form else {
            return panel;
        };
        if let Some(review) = &form.review {
            panel = panel.child(
                Button::new("startup.finance.correct.edit")
                    .label("Change selection")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            let f = &mut this.finance;
                            if f.busy {
                                return;
                            }
                            if let Some(owner) = &mut f.owner {
                                owner.discard_classification();
                            }
                            if let Some(form) = &mut f.correction.form {
                                form.omitted.clear();
                            }
                            f.correction.invalidate();
                            cx.notify();
                        }),
                    ),
            );
            return self.correction_review(panel, review, false, cx);
        }
        let row = &form.row;
        let field = |key: &str| row[key].as_str().unwrap_or("");
        let amount = row["amountMinor"].as_i64().unwrap_or(0);
        let month = field("date").get(..7).unwrap_or("");
        let category = form.category.read(cx).value().to_string();
        let unchanged = row["category"] == category && row["flow"] == form.flow;
        panel = panel
            .child(finance_text("startup.finance.correct.selected", Role::Heading, format!(
                "{} · {} · {} · {} {} · {} · {}", form.account, field("date"), field("merchant"),
                field("formattedAmount"), field("currency"), field("category"), field("flow"))))
            .child(finance_text("startup.finance.correct.scope", Role::Group,
                "This only changes your local CSV entries. The amount, date, merchant and original import ID stay the same. Importing the identical file with the same options will still skip these entries."))
            .child(Input::new(&form.category).aria_label("New category"))
            .child(finance_text("startup.finance.correct.type", Role::Heading, "Transaction type"));
        let mut types = div().flex().flex_wrap().gap_2();
        for (key, label, allowed) in [
            ("expense", "Expense", amount >= 0),
            ("income", "Income", amount <= 0),
            ("refund", "Refund", amount <= 0),
            ("transfer", "Transfer", true),
        ] {
            if !allowed {
                continue;
            }
            types = types.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.correct.type.{key}"
                )))
                .label(label)
                .on_activate(
                    form.flow == key,
                    cx.listener(move |this, _, _, cx| {
                        let f = &mut this.finance;
                        if f.busy {
                            return;
                        }
                        if let Some(form) = &mut f.correction.form {
                            form.flow = key.into();
                        }
                        f.correction.invalidate();
                        cx.notify();
                    }),
                ),
            );
        }
        let description = match form.flow.as_str() {
            "expense" => "Expense increases spending in this category.",
            "income" => "Income adds to posted income.",
            "refund" => "Refund reduces spending in this category.",
            _ => "Transfer excludes the entry from spending and income. It does not move money.",
        };
        let mut scopes = div().flex().flex_wrap().gap_2();
        for (key, label, batch) in [
            ("one", "Just this transaction".to_owned(), false),
            ("month", format!("Matching entries in {month}"), true),
        ] {
            scopes = scopes.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.correct.scope.{key}"
                )))
                .label(label)
                .on_activate(
                    form.batch == batch || batch && field("merchant").trim().is_empty(),
                    cx.listener(move |this, _, _, cx| {
                        let f = &mut this.finance;
                        if f.busy {
                            return;
                        }
                        if let Some(form) = &mut f.correction.form {
                            form.batch = batch;
                            form.omitted.clear();
                        }
                        f.correction.invalidate();
                        cx.notify();
                    }),
                ),
            );
        }
        panel = panel
            .child(types)
            .child(finance_text(
                "startup.finance.correct.effect",
                Role::Group,
                description,
            ))
            .child(finance_text(
                "startup.finance.correct.entries",
                Role::Heading,
                "Which entries should change?",
            ))
            .child(scopes);
        if form.batch {
            panel = panel.child(finance_text("startup.finance.correct.batch", Role::Group,
                "Matches posted entries this month with the same account, currency, merchant spelling, original category, type and amount sign, including matches outside your search. Review up to 50 and exclude individual entries before saving."));
        }
        panel.child(
            Button::new("startup.finance.correct.preview")
                .label("Review changes")
                .on_activate(
                    unchanged || category.trim().is_empty(),
                    cx.listener(|this, _, w, cx| this.finance.preview_correction(w, cx)),
                ),
        )
    }

    fn correction_review(
        &self,
        mut panel: Div,
        review: &Value,
        undo: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let Some(rows) = review["rows"].as_array() else {
            return panel;
        };
        let Some(id) = review["reviewId"].as_str().map(str::to_owned) else {
            return panel;
        };
        let mut entries = rows.iter().collect::<Vec<_>>();
        if !undo && review["batch"] == true {
            entries.extend(review["omittedRows"].as_array().into_iter().flatten());
            entries.sort_by_key(|row| position(row));
        }
        let selection = self
            .correction
            .form
            .as_ref()
            .filter(|form| !undo && form.batch);
        let changed = selection.is_some_and(|form| !reviewed_selection(review, &form.omitted));
        let text = |key: &str| review[key].as_str().unwrap_or("");
        let old = format!("{} · {}", text("oldCategory"), text("oldFlow"));
        let new = format!("{} · {}", text("category"), text("flow"));
        let (from, to, before, after) = if undo {
            (new, old, "after", "before")
        } else {
            (old, new, "before", "after")
        };
        let included = entries
            .len()
            .saturating_sub(selection.map_or(0, |form| form.omitted.len()));
        let noun = if included == 1 { "entry" } else { "entries" };
        panel = panel
            .child(finance_text(
                "startup.finance.correct.review",
                Role::Heading,
                format!(
                    "{} · {} · {} · {} · {included} {noun}",
                    text("account"),
                    text("merchant"),
                    text("month"),
                    text("currency")
                ),
            ))
            .child(finance_text(
                "startup.finance.correct.delta",
                Role::Group,
                format!("{from}  →  {to}"),
            ));
        if entries.len() > 1 && selection.is_some() {
            panel = panel.child(finance_text("startup.finance.correct.matches", Role::Group, format!(
                "{included} of {} matches selected. The transaction you opened stays selected. Excluded entries will keep their current category and type.", entries.len())));
        }
        if !undo {
            let remaining = review["remainingMatches"].as_u64().unwrap_or(0);
            if remaining > 0 {
                panel = panel.child(finance_text(
                    "startup.finance.correct.remaining", Role::Status,
                    format!("{remaining} additional matches are outside this review and will not change. After saving, open one of them to review the next group."),
                ));
            }
        }
        if changed {
            panel = panel.child(finance_text(
                "startup.finance.correct.recalculate",
                Role::Status,
                "The selection changed. Review the updated amounts before saving.",
            ));
        } else {
            panel = panel
                .child(finance_text(
                    "startup.finance.correct.before",
                    Role::Group,
                    format!("These entries now · {}", impact(review, before)),
                ))
                .child(finance_text(
                    "startup.finance.correct.after",
                    Role::Group,
                    format!("After saving · {}", impact(review, after)),
                ));
            for (index, effect) in review["effects"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let change = if (effect["increase"] == true) != undo {
                    "increases"
                } else {
                    "decreases"
                };
                panel = panel.child(finance_text(
                    format!("startup.finance.correct.effect.{index}"),
                    Role::Group,
                    format!(
                        "{} · Spending {change} by {}",
                        effect["category"].as_str().unwrap_or(""),
                        effect["amount"].as_str().unwrap_or("")
                    ),
                ));
            }
            panel = panel.child(finance_text("startup.finance.correct.budget", Role::Group,
            "Recurring estimates and budget progress may change. Saved monthly targets stay unchanged."));
        }
        for (index, row) in entries.into_iter().enumerate() {
            let Some(entry) = position(row) else {
                return panel;
            };
            let anchor = row["selected"] == true;
            let skipped = selection.is_some_and(|form| form.omitted.contains(&entry));
            let chosen = if skipped {
                " · Excluded"
            } else if anchor {
                " · Selected"
            } else {
                ""
            };
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(finance_text(
                    format!("startup.finance.correct.row.{index}"),
                    Role::Group,
                    format!(
                        "Entry {entry} · {} · {}{chosen}",
                        row["date"].as_str().unwrap_or(""),
                        row["amount"].as_str().unwrap_or("")
                    ),
                ));
            if selection.is_some() && !anchor {
                let expected = id.clone();
                line = line.child(
                    Button::new(SharedString::from(format!(
                        "startup.finance.correct.include.{index}"
                    )))
                    .label(format!(
                        "{} entry {entry}",
                        if skipped { "Include" } else { "Exclude" }
                    ))
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, _, cx| {
                            let finance = &mut this.finance;
                            if finance.busy || finance.requires_reopen {
                                return;
                            }
                            let Some(form) = finance.correction.form.as_mut() else {
                                return;
                            };
                            if !form.batch
                                || !form
                                    .review
                                    .as_ref()
                                    .is_some_and(|r| r["reviewId"] == expected)
                            {
                                return;
                            }
                            if skipped {
                                form.omitted.remove(&entry);
                            } else {
                                form.omitted.insert(entry);
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            panel = panel.child(line);
        }
        if changed {
            return panel.child(
                Button::new("startup.finance.correct.recheck")
                    .label("Review selected entries")
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, w, cx| {
                            if this
                                .finance
                                .correction
                                .form
                                .as_ref()
                                .and_then(|form| form.review.as_ref())
                                .is_some_and(|r| r["reviewId"] == id)
                            {
                                this.finance.preview_correction(w, cx);
                            }
                        }),
                    ),
            );
        }
        panel.child(
            Button::new("startup.finance.correct.confirm")
                .label(if undo {
                    "Confirm undo"
                } else {
                    "Save reviewed changes"
                })
                .on_activate(
                    false,
                    cx.listener(move |this, _, w, cx| {
                        this.finance.save_correction(&id, undo, w, cx)
                    }),
                ),
        )
    }

    pub(super) fn correction_feedback(
        &mut self,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        let receipt = self.correction.receipt.as_ref()?;
        if self.state.as_ref()?["revision"] != receipt["revision"] {
            self.correction = Default::default();
            if let Some(owner) = &mut self.owner {
                owner.forget_classification_undo();
            }
            return None;
        }
        let id = receipt["reviewId"].as_str()?.to_owned();
        let mut panel = div().flex().flex_col().gap_2();
        if self.correction.undo_available {
            let count = receipt["rows"].as_array()?.len();
            let noun = if count == 1 { "entry" } else { "entries" };
            panel = panel.child(finance_text("startup.finance.correct.saved", Role::Status,
                format!("Corrected {count} imported {noun} in {}. You can undo this before the next saved change or leaving Finance.",
                    receipt["month"].as_str().unwrap_or(""))))
                .child(Button::new("startup.finance.correct.undo")
                    .label("Review undo")
                    .on_activate(self.busy, cx.listener(move |this, _, _, cx| {
                        let f = &mut this.finance;
                        if !f.busy && f.correction.undo_available && !f.correction.active()
                            && f.correction.receipt.as_ref().is_some_and(|r| r["reviewId"] == id)
                        {
                            f.correction.undo_open = true;
                            cx.notify();
                        }
                    })));
        } else {
            panel = panel.child(finance_text(
                "startup.finance.correct.restored",
                Role::Status,
                self.correction.message.clone(),
            ));
        }
        Some(
            panel.child(
                Button::new("startup.finance.correct.dismiss")
                    .label(if self.correction.undo_available {
                        "Dismiss and close undo"
                    } else {
                        "Dismiss"
                    })
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, _, cx| {
                            let f = &mut this.finance;
                            if f.busy {
                                return;
                            }
                            if let Some(owner) = &mut f.owner {
                                owner.forget_classification_undo();
                            }
                            f.correction = Default::default();
                            cx.notify();
                        }),
                    ),
            ),
        )
    }
}
