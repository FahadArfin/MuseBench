use super::*;
use crate::{
    ordinary_code_actor::FilePreview,
    ordinary_finance_chosen_csv::{Choice, CsvChooser},
};

#[derive(Default)]
pub(super) struct Picker {
    active: Option<(Binding, CsvChooser)>,
    transfer: bool,
}
impl Picker {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
}
impl OrdinaryCodeView {
    pub(super) fn choose_finance_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.actor_stopped || self.finance.busy() || self.finance.unknown {
            return;
        }
        if self.finance.composing(window, cx) {
            self.finance.message = "Finish composing before previewing.".into();
            return;
        }
        let Some(revision) = self.finance.state.as_ref().map(|s| s.revision) else {
            return;
        };
        let binding = Binding {
            text: self.finance.input.read(cx).value().to_string(),
            currency: self.finance.currency.read(cx).value().to_string(),
            account: self.finance.account.read(cx).value().to_string(),
            positive: self.finance.positive_income,
            columns: self.finance.mapping.value(cx),
            revision,
            edit: self.finance.edit,
        };
        if !binding.columns.valid() || binding.account.trim().is_empty() {
            self.finance.message =
                "Name the imported account and choose Date, Description and Amount columns.".into();
            return;
        }
        match CsvChooser::open(window, cx) {
            Ok(chooser) => {
                self.finance.file_picker.active = Some((binding, chooser));
                self.finance.message = "Choose a UTF-8 CSV file up to 2 MiB.".into();
            }
            Err(_) => self.finance.message = "The CSV file picker is unavailable.".into(),
        }
    }
    pub(crate) fn poll_finance_file_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((binding, mut chooser)) = self.finance.file_picker.active.take() else {
            return false;
        };
        if self.finance.file_picker.transfer {
            if self.finance.ticket.is_some() {
                self.finance.file_picker.active = Some((binding, chooser));
                return false;
            }
            self.finance.file_picker.transfer = false;
            chooser.finish();
        }
        let current = !self.closing
            && !self.actor_stopped
            && !self.finance.unknown
            && self.finance.matches(&binding, cx)
            && !self.finance.composing(window, cx);
        let changed = match chooser.poll(current, window, cx) {
            Choice::Pending => false,
            Choice::Closed => return true,
            Choice::Cancelled => {
                self.finance.message =
                    "No CSV was selected, or the import settings changed.".into();
                true
            }
            Choice::Selected(file, grant) => {
                let request = FilePreview {
                    file,
                    grant,
                    currency: binding.currency.clone(),
                    positive: binding.positive,
                    account: binding.account.clone(),
                    columns: binding.columns.clone(),
                    revision: binding.revision,
                };
                match self.actor.finance_file_preview(request) {
                    Ok(ticket) => {
                        self.finance.preview = None;
                        self.finance.portable_preview = None;
                        self.finance.ticket = Some(Pending {
                            purpose: Purpose::FilePreview(binding.clone()),
                            ticket,
                        });
                        self.finance.file_picker.transfer = true;
                        self.finance.message = "Preparing CSV preview…".into();
                    }
                    Err(_) => {
                        chooser.finish();
                        self.finance.message = "The selected CSV is unavailable.".into();
                    }
                }
                true
            }
        };
        self.finance.file_picker.active = Some((binding, chooser));
        changed
    }
}
