//! Review and remove an imported CSV source from the selected disposable Finance profile.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Source {
    id: String,
    institution: String,
    currencies: Vec<String>,
    account_count: usize,
    transaction_count: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
    revision: u64,
    sources: Vec<Source>,
}

impl Source {
    fn name(&self) -> String {
        let name = if self.institution.trim().is_empty() {
            "Imported source"
        } else {
            &self.institution
        };
        if self.currencies.is_empty() {
            name.to_owned()
        } else {
            format!("{} ({})", name, self.currencies.join(", "))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Removal {
    revision: u64,
    removed: Source,
    source_count: usize,
    account_count: usize,
    transaction_count: usize,
}

fn count_label(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

#[derive(Default)]
pub(super) struct SourceUi {
    listing: Option<Listing>,
    selected: Option<Source>,
}

impl Listing {
    fn valid(&self) -> bool {
        let mut ids = HashSet::new();
        self.sources.len() <= 16
            && self.sources.iter().all(|s| {
                !s.id.is_empty()
                    && s.id.encode_utf16().count() <= 250
                    && !s.id.bytes().any(|c| c.is_ascii_control())
                    && ids.insert(&s.id)
                    && s.institution.encode_utf16().count() <= 180
                    && !s.institution.bytes().any(|c| c.is_ascii_control())
                    && s.currencies.len() <= s.account_count
                    && s.currencies
                        .iter()
                        .all(|code| code.len() == 3 && code.bytes().all(|c| c.is_ascii_uppercase()))
                    && s.currencies.windows(2).all(|pair| pair[0] < pair[1])
                    && s.account_count <= 100
                    && s.transaction_count <= 25_000
            })
            && self.sources.iter().map(|s| s.account_count).sum::<usize>() <= 100
            && self
                .sources
                .iter()
                .map(|s| s.transaction_count)
                .sum::<usize>()
                <= 25_000
    }

    fn confirms(&self, source: &Source, receipt: &Removal) -> bool {
        self.revision.checked_add(1) == Some(receipt.revision)
            && &receipt.removed == source
            && self.sources.contains(source)
            && self.sources.len() - 1 == receipt.source_count
            && self
                .sources
                .iter()
                .filter(|s| *s != source)
                .map(|s| s.account_count)
                .sum::<usize>()
                == receipt.account_count
            && self
                .sources
                .iter()
                .filter(|s| *s != source)
                .map(|s| s.transaction_count)
                .sum::<usize>()
                == receipt.transaction_count
    }
}

impl FinanceUi {
    pub(super) fn show_imported_sources(&mut self, result: Result<Value, HostError>) {
        self.sources = SourceUi::default();
        let Some(list) = result
            .ok()
            .and_then(|v| serde_json::from_value::<Listing>(v).ok())
            .filter(Listing::valid)
        else {
            self.message =
                "Could not read the imported sources. Reload Finance and try again.".into();
            return;
        };
        if self
            .state
            .as_ref()
            .is_some_and(|s| s.revision != list.revision)
        {
            self.state = None;
            self.filter_changed();
            self.overview.changed();
            self.preview = None;
        }
        self.message = if list.sources.is_empty() {
            "No imported sources are saved.".into()
        } else {
            String::new()
        };
        self.sources.listing = Some(list);
    }

    pub(super) fn finish_source_removal(
        &mut self,
        revision: u64,
        source: Source,
        result: Result<Value, HostError>,
    ) {
        let listing = self.sources.listing.take();
        self.sources.selected = None;
        let receipt = result.and_then(|value| {
            serde_json::from_value::<Removal>(value).map_err(|_| HostError::UnknownOutcome)
        });
        match receipt {
            Ok(receipt)
                if listing
                    .as_ref()
                    .is_some_and(|l| l.revision == revision && l.confirms(&source, &receipt)) =>
            {
                self.state = None;
                self.overview.changed();
                self.filter_account.clear();
                self.filter_changed();
                self.preview = None;
                self.message = format!(
                    "Removed {} and its {}. Reload Finance to see the updated accounts.",
                    source.name(),
                    count_label(source.transaction_count, "transaction")
                );
            }
            Err(HostError::Rejected | HostError::Stale | HostError::Conflict) => {
                self.message = "The source list changed or removal was rejected. Review imported sources again.".into();
            }
            _ => {
                self.unknown = true;
                self.message = "Removal could not be confirmed. Reopen Finance to check the saved sources before retrying.".into();
            }
        }
    }
}

impl OrdinaryCodeView {
    pub(super) fn finance_source_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy =
            self.closing || self.actor_stopped || self.finance.busy() || self.finance.unknown;
        panel = panel.child(
            Button::new("ordinary.finance.sources")
                .label("Manage imported sources")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.finance.start(
                        &this.actor,
                        json!({"operation":"sources"}),
                        Purpose::Sources,
                    );
                    cx.notify();
                })),
        );
        let Some(listing) = &self.finance.sources.listing else {
            return panel;
        };
        let revision = listing.revision;
        for source in &listing.sources {
            let label = format!(
                "Review {} · {} · {}",
                source.name(),
                count_label(source.account_count, "account"),
                count_label(source.transaction_count, "transaction")
            );
            let choice = source.clone();
            let id = SharedString::from(format!("ordinary.finance.source.review.{}", source.id));
            panel =
                panel.child(
                    Button::new(id)
                        .label(label)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.finance.sources.listing.as_ref().is_some_and(|l| {
                                l.revision == revision && l.sources.contains(&choice)
                            }) {
                                this.finance.sources.selected = Some(choice.clone());
                                cx.notify();
                            }
                        })),
                );
        }
        let Some(source) = self.finance.sources.selected.clone() else {
            return panel;
        };
        panel.child(format!("Remove {} from this profile? This removes {} and {}.", source.name(), count_label(source.account_count, "account"), count_label(source.transaction_count, "transaction")))
            .child(Button::new("ordinary.finance.source.cancel").label("Keep source").disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| { this.finance.sources.selected = None; cx.notify(); })))
            .child(Button::new("ordinary.finance.source.remove").label("Remove imported source").disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.finance.sources.selected.as_ref() == Some(&source)
                        && this.finance.sources.listing.as_ref().is_some_and(|l| l.revision == revision && l.sources.contains(&source)) {
                        let params = json!({"operation":"removeSource","revision":revision,"itemId":source.id,"accountCount":source.account_count,"transactionCount":source.transaction_count});
                        this.finance.start(&this.actor, params, Purpose::RemoveSource(revision, source.clone()));
                        cx.notify();
                    }
                })))
    }
}
