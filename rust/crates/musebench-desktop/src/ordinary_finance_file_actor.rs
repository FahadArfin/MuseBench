use super::*;
use crate::{ordinary_finance_chosen_csv::{ChosenFinanceCsv, FinanceCsvReadError}, platform_runtime::FileGrantCapability};
use musebench_platform::services::FilePurpose;
use std::fs::File;

pub(crate) struct FilePreview {
    pub file: File,
    pub grant: FileGrantCapability,
    pub currency: String,
    pub positive: bool,
    pub account: String,
    pub columns: FinanceColumns,
    pub revision: u64,
}
impl OrdinaryCodeActor {
    pub(crate) fn finance_file_preview(
        &self,
        request: FilePreview,
    ) -> Result<FinanceTicket, HostError> {
        if request.grant.purpose() != FilePurpose::FinanceCsv
            || !request.grant.is_current()
            || !request.columns.valid()
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::FinanceFile(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(FinanceTicket(rx))
    }
}
impl Lane {
    pub(crate) fn finance_file_preview(
        &mut self,
        mut request: FilePreview,
    ) -> Result<Value, HostError> {
        if request.grant.purpose() != FilePurpose::FinanceCsv || !request.grant.is_current() {
            return Err(HostError::Rejected);
        }
        // Conflict on this file-preview channel denotes the local size check.
        let chosen = ChosenFinanceCsv::read(&mut request.file, &request.grant)
            .map_err(|error| match error {
                FinanceCsvReadError::TooLarge => HostError::Conflict,
                _ => HostError::Rejected,
            })?;
        let result=self.finance_with_csv(json!({"operation":"filePreview","name":chosen.name,"bytes":chosen.len(),"sha256":chosen.sha256,"revision":request.revision,
            "currency":request.currency,"positive":if request.positive{"income"}else{"expense"},"accountName":request.account,"columns":request.columns}),
            Instant::now()+Duration::from_secs(30),Some(chosen.text()?));
        if !request.grant.is_current() {
            self.worker.finance_forget_import();
            return Err(HostError::Rejected);
        }
        // Preserve the size signal exclusively for the local file check.
        result.map_err(|error| match error {
            HostError::Conflict => HostError::Rejected,
            other => other,
        })
    }
}
