use super::*;
use crate::protection::{SecretProtector, SecretPurpose};
use musebench_core::finance::{ordinary_amount::OrdinaryCurrency, ordinary_insights::Report};
use serde_json::{json, Value};
use FinancePublicationError::{Rejected, Stale, Unknown};
mod model_question { include!("ordinary_finance_model_question.rs"); }
mod classification { include!("ordinary_finance_classification.rs"); }
pub(super) use classification::imported_account;
pub use model_question::FinanceQuestionReview;


// Only the existing ordinary Finance profile may supply a ledger. For a new
// profile, browsing must not create a ledger, Finance directory or owner marker.
pub struct OrdinaryFinanceReader {
    source: ReaderSource,
    provider: Option<super::provider_reader::Basis>,
    archive: Option<[u8; 32]>,
}
/// The startup UI can browse immediately. The two destructive methods still
/// require the same one-use listing or clear grant that the full workspace uses.
pub struct OrdinaryFinanceWorkspace {
    reader: OrdinaryFinanceReader,
    reviewed_budget: Option<ReviewedBudget>,
    bank_review: Option<super::FinanceBankReview>,
    reviewed_transfer: Option<super::FinanceTransferReview>,
    classification: classification::Changes,
}
enum ReviewedBudget {
    Set(Value),
    Remove { review: Value, cipher: [u8;32] },
}
impl OrdinaryFinanceWorkspace {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        Ok(Self {
            reader: OrdinaryFinanceReader::open(profile)?,
            reviewed_budget: None,
            bank_review: None,
            reviewed_transfer: None,
            classification: Default::default(),
        })
    }
    pub fn reader(&mut self) -> &mut OrdinaryFinanceReader {
        &mut self.reader
    }
    pub fn review_transfer(&mut self,revision:i64,include_statements:bool)->Result<super::FinanceTransferReview,FinancePublicationError>{
        self.review_transfer_kind(revision,if include_statements {super::transfer::ExportScope::SavedBanks} else {super::transfer::ExportScope::Local})
    }
    pub fn review_archived_transfer(&mut self,revision:i64)->Result<super::FinanceTransferReview,FinancePublicationError>{
        self.review_transfer_kind(revision,super::transfer::ExportScope::PreviousArchive)
    }
    fn review_transfer_kind(&mut self,revision:i64,scope:super::transfer::ExportScope)->Result<super::FinanceTransferReview,FinancePublicationError>{
        self.reviewed_transfer=None;
        let ReaderSource::Existing(owner)=&self.reader.source else{return Err(Rejected);};
        // Historical display defaults never supply transfer data. Reopen the
        // authenticated source, validate every selected row against the existing
        // migration format, and bind the review to the reader's exact snapshot.
        let review=owner.review_transfer_source(revision,scope)?;
        review.check_source(owner, self.reader.provider.as_ref().map(|b| b.cipher), self.reader.archive)?;
        self.reviewed_transfer=Some(review.clone());
        Ok(review)
    }
    pub fn export_transfer(&mut self,review:&super::FinanceTransferReview,folder:&crate::windows_services::FinanceExportFolder,current:impl Fn()->bool)->Result<String,FinancePublicationError>{
        if self.reviewed_transfer.take().as_ref()!=Some(review){return Err(Stale);}
        let ReaderSource::Existing(owner)=&self.reader.source else{return Err(Rejected);};
        review.check_source(owner, self.reader.provider.as_ref().map(|b| b.cipher), self.reader.archive)?;
        owner.write_transfer(review,folder,current)
    }
    pub fn cancel_bank_review(&mut self) { self.bank_review=None; }
    pub fn bank_review(&mut self, revision:i64, action:super::FinanceBankAction)->Result<super::FinanceBankReview,super::PlaidError>{
        self.bank_review=None;
        let (Some(basis),ReaderSource::Existing(owner))=(&self.reader.provider,&mut self.reader.source) else {return Err(super::PlaidError::local("Set up your Plaid connection first."));};
        let review=super::plaid_runtime::review(owner,basis,revision,action)?;
        self.bank_review=Some(review.clone());
        Ok(review)
    }
    pub fn bank_run(&mut self,review:&super::FinanceBankReview,clock:fn()->String)->Result<super::FinanceBankResult,super::PlaidError>{
        self.bank_run_with(review,"",super::plaid_runtime::Transport::FixedHttps(clock))
    }
    #[cfg(test)]
    pub(crate) fn bank_run_loopback(&mut self,review:&super::FinanceBankReview,at:&str,port:u16)->Result<super::FinanceBankResult,super::PlaidError>{
        self.bank_run_with(review,at,super::plaid_runtime::Transport::Loopback(port))
    }
    fn bank_run_with(&mut self,review:&super::FinanceBankReview,at:&str,transport:super::plaid_runtime::Transport)->Result<super::FinanceBankResult,super::PlaidError>{
        if self.bank_review.take().as_ref()!=Some(review){return Err(super::PlaidError::stale());}
        let (Some(basis),ReaderSource::Existing(owner))=(&mut self.reader.provider,&mut self.reader.source) else {return Err(super::PlaidError::stale());};
        owner.forget_import();owner.reviews=Default::default();owner.pages.clear();self.reviewed_budget=None;
        super::plaid_runtime::run(owner,basis,review,at,transport)
    }
    /// Save a local Plaid configuration. Credentials never appear in the receipt.
    pub fn configure_local(&mut self, revision: i64, client_id: &str, secret: &str, environment: &str) -> Result<Value, FinancePublicationError> {
        self.reviewed_budget = None;
        if let ReaderSource::Empty(roots) = &self.reader.source {
            verify_empty_revision(roots, revision)?;
            let owner = OrdinaryFinanceOwner::open(roots.clone()).map_err(|_| Rejected)?;
            self.reader.source = ReaderSource::Existing(owner);
        }
        let ReaderSource::Existing(owner) = &mut self.reader.source else { return Err(Rejected); };
        if let Some(basis) = self.reader.provider.as_mut() {
            owner.configure_provider(basis, revision, client_id, secret, environment)
        } else {
            let (basis, result) = owner.configure_from_local(revision, client_id, secret, environment)?;
            self.reader.provider = Some(basis);
            Ok(result)
        }
    }
    fn write_owner(&mut self) -> Result<&mut OrdinaryFinanceOwner, FinancePublicationError> {
        if self.reader.provider.is_some() {
            return Err(Rejected);
        }
        if let ReaderSource::Empty(roots) = &self.reader.source {
            empty_directory(roots).map_err(|_| Stale)?;
            let owner = OrdinaryFinanceOwner::open(roots.clone()).map_err(|_| Rejected)?;
            self.reader.source = ReaderSource::Existing(owner);
        }
        match &mut self.reader.source {
            ReaderSource::Existing(owner) => Ok(owner),
            ReaderSource::Empty(_) => Err(Rejected),
        }
    }
    pub fn budget_review(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        category: &str,
        amount: &str,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.reviewed_budget = None;
        if !category_ok(category) || amount.encode_utf16().count() > 80 {
            return Err(Rejected);
        }
        let Some(currency) = OrdinaryCurrency::for_code(code) else {
            return Ok(None);
        };
        let target = musebench_core::finance_protocol::parse_budget(
            amount,
            code,
            &super::summary::Currency {
                code,
                digits: currency.digits,
            },
        )
        .map_err(|_| Rejected)?;
        if target < 0 {
            return Err(Rejected);
        }
        let request = json!({"operation":"budgetReview","revision":revision,"month":month,"currency":code,"category":category});
        let Some(current) = self.reader.read_report(&request, today)? else {
            return Ok(None);
        };
        let review = json!({"current":current,"amount":amount,"amountMinor":target,"formattedAmount":currency.format(target,false,false).ok_or(Rejected)?});
        self.reviewed_budget = Some(ReviewedBudget::Set(review.clone()));
        Ok(Some(review))
    }
    pub fn budget_set(
        &mut self,
        review: &Value,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if !matches!(self.reviewed_budget.take(), Some(ReviewedBudget::Set(held)) if &held == review) {
            return Err(Stale);
        }
        let current = &review["current"];
        let request = json!({"operation":"budgetSet","revision":current["revision"],"month":current["month"],"currency":current["currency"],"category":current["category"],"amount":review["amount"],"expectedMinor":current["budgetMinor"]});
        if let (Some(basis),ReaderSource::Existing(owner))=(&mut self.reader.provider,&mut self.reader.source){
            let digits=current["digits"].as_u64().and_then(|n|u8::try_from(n).ok()).ok_or(Rejected)?;
            owner.forget_import();
            owner.reviews=Default::default();
            return owner.provider_budget_set(basis,&request,digits).map(Some);
        }
        self.write_owner()?.direct(&request, today)
    }
    pub fn budget_remove_review(
        &mut self, revision: i64, month: &str, code: &str, category: &str, today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.reviewed_budget = None;
        if !category_ok(category) || OrdinaryCurrency::for_code(code).is_none() {
            return Err(Rejected);
        }
        let request = json!({"operation":"budgetReview","revision":revision,"month":month,"currency":code,"category":category});
        let Some(current) = self.reader.read_report(&request,today)? else { return Ok(None); };
        let legacy_null = current["budgetMinor"].is_null();
        if !legacy_null && !current["budgetMinor"].as_i64()
            .is_some_and(|prior| (0..=9_007_199_254_740_991).contains(&prior)) {
            return Err(Rejected);
        }
        let ReaderSource::Existing(owner) = &self.reader.source else { return Ok(None); };
        let cipher = match &self.reader.provider {
            Some(basis) if !basis.read_only => basis.cipher,
            Some(_) => return Err(Rejected),
            None => owner.cold_state.as_ref().and_then(|state| state.cipher).ok_or(Stale)?,
        };
        // The budget report uses null for both an absent key and an original
        // explicit null. Only the latter is a saved target eligible for removal.
        if legacy_null {
            let mut sealed = owner.ciphertext(Some(cipher))?.ok_or(Stale)?;
            let plain = crate::protection::open_ordinary_record(&mut sealed,SecretPurpose::Finance)
                .map_err(|_| Rejected)?;
            let ledger: super::budget::Members<'_> = serde_json::from_slice(plain).map_err(|_| Rejected)?;
            let budgets: super::budget::Members<'_> =
                serde_json::from_str(super::budget::field(&ledger,"budgets")?.get()).map_err(|_| Rejected)?;
            let key = format!("{code}:{category}");
            if !budgets.get(serde_bytes::Bytes::new(key.as_bytes())).is_some_and(|raw| raw.get()=="null") {
                return Ok(None);
            }
        }
        let review = json!({"current":current,"action":"remove","legacyNullTarget":legacy_null,"reviewId":super::budget::uuid()?});
        self.reviewed_budget = Some(ReviewedBudget::Remove { review: review.clone(), cipher });
        Ok(Some(review))
    }

    pub fn budget_remove(
        &mut self, review: &Value, _today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let Some(ReviewedBudget::Remove { review: held, cipher }) = self.reviewed_budget.take() else {
            return Err(Stale);
        };
        if &held != review { return Err(Stale); }
        let current = &held["current"];
        let request = json!({"operation":"budgetRemove","revision":current["revision"],"month":current["month"],"currency":current["currency"],"category":current["category"],"expectedMinor":current["budgetMinor"]});
        let ReaderSource::Existing(owner) = &mut self.reader.source else { return Err(Stale); };
        let result = if let Some(basis) = self.reader.provider.as_mut() {
            if basis.cipher != cipher { return Err(Stale); }
            owner.provider_budget_remove(basis,&request)?
        } else {
            owner.remove_direct_budget(&request,cipher)?
        };
        owner.forget_import();
        owner.reviews = Default::default();
        owner.pages.clear();
        Ok(Some(result))
    }

    pub fn csv_action(
        &mut self,
        p: &Value,
        file: Option<&str>,
        at: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if !matches!(
            p["operation"].as_str(),
            Some("preview" | "filePreview" | "commit")
        ) {
            return Err(Rejected);
        }
        if p["operation"] == "commit" {
            self.reviewed_budget = None;
            if matches!(self.reader.source, ReaderSource::Empty(_)) {
                return Err(Stale);
            }
        }
        if let (Some(basis),ReaderSource::Existing(owner))=(&mut self.reader.provider,&mut self.reader.source){
            return owner.csv_with_basis(p, file, at, Some(basis), true);
        }
        self.write_owner()?.csv_with_basis(p, file, at, None, true)
    }
    pub fn reviewed_csv_months(&mut self, id: &str, revision: i64, offset: usize) -> Result<Value, FinancePublicationError> {
        let ReaderSource::Existing(owner) = &mut self.reader.source else { return Err(Stale); };
        owner.reviewed_csv_months(id, revision, offset)
    }
    pub fn reviewed_csv_rows(&mut self, id: &str, revision: i64, filter: &str, offset: usize) -> Result<Value, FinancePublicationError> {
        let ReaderSource::Existing(owner) = &mut self.reader.source else { return Err(Stale); };
        owner.reviewed_csv_rows(id, revision, filter, offset)
    }
    pub fn discard_csv(&mut self) {
        if let ReaderSource::Existing(owner) = &mut self.reader.source {
            owner.forget_import();
        }
    }
    pub fn source_action(&mut self, p: &Value) -> Result<Option<Value>, FinancePublicationError> {
        if let (Some(basis),ReaderSource::Existing(owner))=(&mut self.reader.provider,&mut self.reader.source){
            if matches!(p["operation"].as_str(), Some("removeSource" | "clearLocal")) {
                self.reviewed_budget = None;
            }
            let receipt = owner.sources_with_basis(p, Some(basis))?;
            if p["operation"] == "clearLocal" && receipt.is_some() {
                self.reader.provider = None;
            }
            return Ok(receipt);
        }
        if matches!(p["operation"].as_str(), Some("removeSource" | "clearLocal")) {
            self.reviewed_budget = None;
        }
        if !matches!(
            p["operation"].as_str(),
            Some("sources" | "removeSource" | "clearReview" | "clearLocal" | "clearCancel")
        ) {
            return Err(Rejected);
        }
        match &mut self.reader.source {
            ReaderSource::Existing(owner) => owner.direct(p, ""),
            ReaderSource::Empty(roots) => {
                if !SecretProtector::windows().available(SecretPurpose::Finance) {
                    return Err(Rejected);
                }
                empty_directory(roots).map_err(|_| Stale)?;
                if p == &json!({"operation":"sources"}) {
                    Ok(Some(json!({"revision":0,"sources":[]})))
                } else {
                    Ok(None)
                }
            }
        }
    }
}
enum ReaderSource {
    Existing(OrdinaryFinanceOwner),
    Empty(OrdinarySourceRoots),
}
fn empty_directory(roots: &OrdinarySourceRoots) -> Result<(), ProfileError> {
    roots.revalidate()?;
    let parent = &roots.handles.directories[0].file;
    for (name, file) in [(MARKER, true), (DIR, false)] {
        match open_relative(parent, name, false, file) {
            Err(ProfileError::MissingEntry) => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(ProfileError::IdentityChanged),
        }
    }
    roots.revalidate()
}
fn verify_empty_revision(
    roots: &OrdinarySourceRoots,
    revision: i64,
) -> Result<(), FinancePublicationError> {
    if !SecretProtector::windows().available(SecretPurpose::Finance) {
        return Err(Rejected);
    }
    empty_directory(roots).map_err(|_| Stale)?;
    if revision != 0 {
        return Err(Stale);
    }
    Ok(())
}
impl OrdinaryFinanceReader {
    pub fn archived_statements(&mut self, transactions: bool, offset: usize) -> Result<Option<Value>, FinancePublicationError> {
        let kind=if transactions {statements::Page::Transactions} else {statements::Page::Accounts};
        self.disconnected_page(kind,offset)
    }
    pub fn archived_statement_sources(&mut self, offset:usize)->Result<Option<Value>,FinancePublicationError>{
        self.disconnected_page(statements::Page::Sources,offset)
    }
    /// Review an already opened statement archive without consulting the
    /// active ledger. The archive digest remains private to this reader.
    pub fn review_archived_transactions(
        &mut self,
        filter: &Value,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let ReaderSource::Existing(owner) = &self.source else { return Err(Stale) };
        owner.review_statement_transactions(filter, offset, &mut self.archive)
    }
    /// With no currency, return one row per saved currency. With a code,
    /// return only transactions denominated in that currency, newest first.
    pub fn archived_currency_page(
        &mut self, code: Option<[u8; 3]>, offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let kind = code.map_or(statements::Page::Currencies, statements::Page::InCurrency);
        self.disconnected_page(kind, offset)
    }
    /// End an explicit archive review so the next read binds a fresh
    /// authenticated snapshot. This does not reopen or mutate the ledger.
    pub fn restart_archived_review(&mut self) {
        self.archive = None;
    }
    fn disconnected_page(&mut self,kind:statements::Page,offset:usize)->Result<Option<Value>,FinancePublicationError>{
        match &self.source {
            ReaderSource::Existing(owner) => owner.statement_page(kind, offset, &mut self.archive),
            ReaderSource::Empty(roots) => { empty_directory(roots).map_err(|_| Stale)?; Ok(None) }
        }
    }
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let source = match OrdinaryFinanceOwner::open_scoped(roots.clone(), false) {
            Ok(owner) => ReaderSource::Existing(owner),
            Err(ProfileError::MissingEntry) => {
                empty_directory(&roots)?;
                ReaderSource::Empty(roots)
            }
            Err(e) => return Err(e),
        };
        Ok(Self {
            source,
            provider: None,
            archive: None,
        })
    }
    /// Reads startup accounts, statement currencies and overview from one
    /// authenticated copy of the ledger and its matching revision.
    pub fn dashboard(
        &mut self,
        month: &str,
        code: &str,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let currency = OrdinaryCurrency::for_code(code).ok_or(Rejected)?;
        musebench_core::finance::date::finance_date(&json!(format!("{month}-01")))
            .map_err(|_| Rejected)?;
        // Returning to the dashboard ends a sequence of archive pages.
        // A subsequent review can now take a fresh protected snapshot.
        self.archive = None;
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                let has_archive=owner.has_statement_archive()?;
                if self.provider.is_none() {
                    match owner.dashboard(month, code, today, currency) {
                        Ok(mut value) if !value.is_null() => {value["state"]["hasArchivedStatements"]=json!(has_archive);if has_archive{value["state"]["hasTransferData"]=json!(true);}return Ok(Some(value));},
                        Err(Unknown) => return Err(Unknown),
                        Err(Stale) => return Err(Stale),
                        _ => {}
                    }
                    // A reader previously bound to CSV cannot change owners.
                    if owner.has_cold_basis() {
                        return Err(Stale);
                    }
                }
                owner.read_provider(
                    &mut self.provider,
                    super::provider_reader::Read::Dashboard(month, code, today, currency),
                ).map(|result| result.map(|mut v| {
                    v["state"]["hasArchivedStatements"] = json!(has_archive);
                    if has_archive {
                        v["state"]["hasTransferData"] = json!(true);
                    }
                    v
                }))
            }
            ReaderSource::Empty(roots) => {
                verify_empty_revision(roots, 0)?;
                let state = json!({"revision":0,"accounts":[],"transactionCount":0});
                let result = build_dashboard(None, &state, month, code, today, currency)?;
                empty_directory(roots).map_err(|_| Stale)?;
                Ok(Some(result))
            }
        }
    }
    pub fn state(&mut self) -> Result<Value, FinancePublicationError> {
        if !SecretProtector::windows().available(SecretPurpose::Finance) {
            return Err(Rejected);
        }
        match &mut self.source {
            ReaderSource::Empty(roots) => {
                empty_directory(roots).map_err(|_| Stale)?;
                Ok(json!({"revision":0,"accounts":[],"transactionCount":0}))
            }
            ReaderSource::Existing(owner) => owner
                .direct(&json!({"operation":"state"}), "")?
                .ok_or(Rejected),
        }
    }
    pub fn account_page(
        &mut self,
        revision: i64,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                if self.provider.is_some() {
                    return owner.read_provider(
                        &mut self.provider,
                        super::provider_reader::Read::Accounts(revision, offset),
                    );
                }
                let value = owner.account_page(revision, offset)?;
                Ok((!value.is_null()).then_some(value))
            }
            ReaderSource::Empty(roots) => {
                verify_empty_revision(roots, revision)?;
                Ok(super::account_page::project(None, revision, offset))
            }
        }
    }
    pub fn budget_page(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        today: &str,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.budget_selection(revision, month, code, today, offset, None)
    }
    /// Search the selected month's categories plus saved targets in the same
    /// currency. A lookup only reads the ledger and never issues a save grant.
    pub fn budget_selection(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        today: &str,
        offset: usize,
        selection: Option<(&str, &str)>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let mut params = json!({"revision":revision,"month":month,"currency":code,"offset":offset});
        if let Some((query, mode)) = selection {
            if query.encode_utf16().count() > 80
                || !matches!(mode, "all" | "targeted" | "over" | "untargeted")
                || offset >= 25_100
                || offset % super::budget_inventory::CHOICES != 0
            {
                return Err(Rejected);
            }
            params["choice"] = json!({"query":query, "mode":mode});
        }
        self.read_budget_inventory(params, today)
    }

    /// Read-only table filters include categories that cannot be edited.
    pub fn filtered_budget_page(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        today: &str,
        offset: usize,
        mode: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if offset % 50 != 0 || !matches!(mode, "all" | "over" | "within" | "untargeted") {
            return Err(Rejected);
        }
        self.read_budget_inventory(json!({
            "revision":revision,"month":month,"currency":code,"offset":offset,"budgetFilter":mode
        }), today)
    }

    fn read_budget_inventory(
        &mut self,
        params: Value,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let revision = params["revision"].as_i64().ok_or(Rejected)?;
        let code = params["currency"].as_str().ok_or(Rejected)?;
        let month = params["month"].as_str().ok_or(Rejected)?;
        let currency = OrdinaryCurrency::for_code(code).ok_or(Rejected)?;
        musebench_core::finance::date::finance_date(&json!(format!("{month}-01")))
            .map_err(|_| Rejected)?;
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                if self.provider.is_some() {
                    return owner.read_provider(
                        &mut self.provider,
                        super::provider_reader::Read::Budgets(&params, today, currency),
                    );
                }
                let value = owner.budget_page(&params, today, currency.digits)?;
                Ok((!value.is_null()).then_some(value))
            }
            ReaderSource::Empty(roots) => {
                verify_empty_revision(roots, revision)?;
                Ok(super::budget_inventory::project(
                    None,
                    &params,
                    today,
                    currency.digits,
                ))
            }
        }
    }
    /// Bounded native-only, read-only projection. Uses the same authenticated
    /// snapshot and revision checks as the original monthly transaction list.
    pub fn review_transactions(
        &mut self,
        revision: i64,
        filter: &Value,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        match &mut self.source {
            ReaderSource::Existing(owner) if self.provider.is_some() => owner.read_provider(
                &mut self.provider,
                super::provider_reader::Read::ReviewTransactions(revision, filter, offset),
            ),
            ReaderSource::Existing(owner) => {
                let page = owner.review_transactions(revision, filter, offset)?;
                Ok((!page.is_null()).then_some(page))
            }
            ReaderSource::Empty(roots) => {
                verify_empty_revision(roots, revision)?;
                transactions::review_local(None, revision, filter, offset)
            }
        }
    }
    pub fn monthly_transactions(
        &mut self,
        params: &Value,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                if self.provider.is_some() {
                    return owner.read_provider(
                        &mut self.provider,
                        super::provider_reader::Read::Transactions(params, offset),
                    );
                }
                let value = owner.monthly_transactions(params, offset)?;
                Ok((!value.is_null()).then_some(value))
            }
            ReaderSource::Empty(roots) => {
                if !SecretProtector::windows().available(SecretPurpose::Finance) {
                    return Err(Rejected);
                }
                empty_directory(roots).map_err(|_| Stale)?;
                Ok(Some(transactions::empty_monthly(params)?))
            }
        }
    }
    pub fn report_page(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        today: &str,
        topic: &str,
        offset: usize,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let p = json!({"revision":revision,"month":month,"currency":code,"topic":topic});
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                if self.provider.is_some() {
                    return owner.read_provider(
                        &mut self.provider,
                        super::provider_reader::Read::Page(&p, today, offset),
                    );
                }
                let value = owner.report_page(&p, today, offset)?;
                Ok((!value.is_null()).then_some(value))
            }
            ReaderSource::Empty(roots) => {
                verify_empty_revision(roots, revision)?;
                Ok(super::report_page::from_plain(
                    None, revision, month, code, today, topic, offset,
                ))
            }
        }
    }
    pub fn activity(&mut self, params: &Value) -> Result<Option<Value>, FinancePublicationError> {
        if params["operation"] != "transactions" {
            return Err(Rejected);
        }
        match &mut self.source {
            ReaderSource::Existing(owner) => owner.direct(params, ""),
            ReaderSource::Empty(roots) => {
                if !SecretProtector::windows().available(SecretPurpose::Finance) {
                    return Err(Rejected);
                }
                empty_directory(roots).map_err(|_| Stale)?;
                Ok(Some(transactions::empty_activity(params)?))
            }
        }
    }
    pub fn overview(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.read_report(
            &json!({"operation":"overview","month":month,"revision":revision,"currency":code}),
            today,
        )
    }
    pub fn question(
        &mut self,
        revision: i64,
        month: &str,
        code: &str,
        topic: &str,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if !matches!(topic, "spending" | "recurring" | "duplicates" | "balances") {
            return Err(Rejected);
        }
        self.read_report(&json!({"operation":"question","month":month,"revision":revision,"currency":code,"topic":topic}),today)
    }
    fn read_report(
        &mut self,
        p: &Value,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        match &mut self.source {
            ReaderSource::Existing(owner) => {
                if self.provider.is_some() {
                    if !matches!(p["operation"].as_str(), Some("question" | "overview" | "budgetReview")) {
                        return Err(Rejected);
                    }
                    return owner.read_provider(
                        &mut self.provider,
                        super::provider_reader::Read::Report(p, today),
                    );
                }
                owner.direct(p, today)
            }
            ReaderSource::Empty(roots) => {
                if !SecretProtector::windows().available(SecretPurpose::Finance) {
                    return Err(Rejected);
                }
                empty_directory(roots).map_err(|_| Stale)?;
                if p["revision"] != 0 {
                    return Err(Stale);
                }
                let Some(currency) = p["currency"].as_str().and_then(OrdinaryCurrency::for_code)
                else {
                    return Ok(None);
                };
                let mut summary = super::summary::project_plain(None, p, today, currency.digits)
                    .map_err(|_| Rejected)?;
                if p["operation"] == "budgetReview" {
                    summary["budgetMinor"] = Value::Null;
                }
                let result = display_report(p, summary, currency)?;
                empty_directory(roots).map_err(|_| Stale)?;
                Ok(result)
            }
        }
    }
}

pub(super) fn prior_budget(plain: Option<&[u8]>, p: &Value) -> Option<Value> {
    let Some(plain) = plain else {
        return Some(Value::Null);
    };
    let ledger: budget::Members = serde_json::from_slice(plain).ok()?;
    let budgets: budget::Members =
        serde_json::from_str(budget::field(&ledger, "budgets").ok()?.get()).ok()?;
    let key = format!("{}:{}", p["currency"].as_str()?, p["category"].as_str()?);
    let Some(value) = budgets.get(serde_bytes::Bytes::new(key.as_bytes())) else {
        return Some(Value::Null);
    };
    let value = serde_json::from_str::<Option<f64>>(value.get()).ok()?;
    match value {
        None => Some(Value::Null),
        Some(v)
            if v.fract() == 0.0
                && v.abs() <= 9_007_199_254_740_991.0
                && !(v == 0.0 && v.is_sign_negative()) =>
        {
            Some(json!(v as i64))
        }
        _ => None,
    }
}
pub(super) fn category_ok(category: &str) -> bool {
    let js_space = |c: char| c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace());
    !category.is_empty()
        && category.trim_matches(js_space) == category
        && category.encode_utf16().count() <= 80
        && !category.chars().any(|c| c <= '\u{001f}' || c == '\u{007f}')
}
impl OrdinaryFinanceOwner {
    pub(crate) fn has_source_review(&self) -> bool {
        self.reviews.has_sources()
    }
    pub(crate) fn has_cold_basis(&self) -> bool {
        self.cold_state.is_some()
    }
    pub(crate) fn direct(
        &mut self,
        p: &Value,
        today: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let op = p["operation"].as_str().ok_or(Rejected)?;
        if self.unknown {
            return Err(Unknown);
        }
        if matches!(
            op,
            "sources" | "removeSource" | "clearReview" | "clearLocal" | "clearCancel"
        ) {
            return self.direct_sources(p);
        }
        self.reviews.clear_selection();
        if op == "transactions" {
            return self.native_activity(p);
        }
        let fields: &[&str] = match op {
            "state" => &["operation"],
            "overview" => &["operation", "revision", "currency", "month"],
            "question" => &["operation", "revision", "currency", "month", "topic"],
            "budgetReview" => &["operation", "revision", "currency", "month", "category"],
            "budgetSet" => &[
                "operation",
                "revision",
                "currency",
                "month",
                "category",
                "amount",
                "expectedMinor",
            ],
            _ => return Ok(None),
        };
        if !p
            .as_object()
            .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|k| o.contains_key(*k)))
        {
            return Err(Rejected);
        }
        if op == "state" {
            let s = self.cold_state(None)?;
            return Ok((!s.is_null()).then_some(s));
        }
        let code = p["currency"].as_str().ok_or(Rejected)?;
        if code.len() != 3 || !code.bytes().all(|c| c.is_ascii_uppercase()) {
            return Err(Rejected);
        }
        let month = p["month"].as_str().ok_or(Rejected)?;
        musebench_core::finance::date::finance_date(&json!(format!("{month}-01")))
            .map_err(|_| Rejected)?;
        if !p["revision"]
            .as_i64()
            .is_some_and(|n| n.unsigned_abs() <= 9_007_199_254_740_991)
            || op == "question"
                && !matches!(
                    p["topic"].as_str(),
                    Some("recurring" | "duplicates" | "balances" | "spending")
                )
            || op.starts_with("budget") && !p["category"].as_str().is_some_and(category_ok)
        {
            return Err(Rejected);
        }
        let Some(currency) = OrdinaryCurrency::for_code(code) else {
            return Ok(None);
        };
        if op == "budgetSet" {
            return self.direct_budget(p, currency);
        }
        let s = if matches!(op, "overview" | "question") {
            self.desktop_insights(p, today, currency.digits)?
        } else {
            self.cold_insights(p, None, today, currency.digits)?
        };
        if s.is_null() {
            return Ok(None);
        }
        display_report(p, s, currency)
    }
}
// Keep these cues out of the original overview response. The account
// dashboard can offer a saved budget even after its source is disconnected.
pub(super) fn dashboard_cues<'a>(
    state: &mut Value,
    summary: &Value,
    budget_keys: impl Iterator<Item = &'a [u8]>,
) {
    let codes: std::collections::BTreeSet<_> = budget_keys.filter_map(|key| {
        if key.get(3) != Some(&b':') {
            return None;
        }
        let code = std::str::from_utf8(&key[..3]).ok()?;
        OrdinaryCurrency::for_code(code).map(|_| code)
    }).collect();
    state["budgetCurrencies"] = json!(codes);
    if let (Some(recurring), Some(duplicates)) =
        (summary["recurringCount"].as_u64(), summary["duplicateCount"].as_u64())
    {
        state["recurringCount"] = json!(recurring);
        state["duplicateCount"] = json!(duplicates);
    }
}

pub(super) fn build_dashboard(
    plain: Option<&[u8]>,
    state: &Value,
    month: &str,
    code: &str,
    today: &str,
    currency: OrdinaryCurrency,
) -> Result<Value, FinancePublicationError> {
    let params =
        json!({"operation":"overview","revision":state["revision"],"month":month,"currency":code});
    let (mut summary, codes) = super::summary::dashboard_summary(plain, &params, today, currency.digits)
        .map_err(|_| Rejected)?;
    let mut state = state.clone();
    let has_local=if let Some(raw)=plain{
        let row:budget::Members=serde_json::from_slice(raw).map_err(|_|Rejected)?;
        let sources:Vec<&serde_json::value::RawValue>=serde_json::from_str(budget::field(&row,"items")?.get()).map_err(|_|Rejected)?;
        let budgets:budget::Members=serde_json::from_str(budget::field(&row,"budgets")?.get()).map_err(|_|Rejected)?;
        dashboard_cues(&mut state, &summary, budgets.keys().map(|key| &key[..]));
        !sources.is_empty() || !budgets.is_empty()
    }else{false};
    state["hasLocalTransferData"]=json!(has_local);
    state["hasSavedBankStatements"]=json!(false);
    state["hasArchivedStatements"]=json!(false);
    state["hasTransferData"]=json!(has_local);
    state["currencies"] = codes;
    let cards = summary.as_object_mut().and_then(|s| s.remove("spendingCards"));
    let overview = if summary.is_null() {
        None
    } else {
        display_report(&params, summary, currency)?
    };
    Ok(json!({"state":state,"overview":overview,"spendingCards":cards}))
}
pub(super) fn display_report(
    p: &Value,
    s: Value,
    currency: OrdinaryCurrency,
) -> Result<Option<Value>, FinancePublicationError> {
    let month = &p["month"];
    let code = &p["currency"];
    if p["operation"] == "budgetReview" {
        let spent = s["categories"]
            .as_array()
            .ok_or(Rejected)?
            .first()
            .map(|v| v["amountMinor"].as_i64().ok_or(Rejected))
            .transpose()?
            .unwrap_or(0);
        let prior = &s["budgetMinor"];
        let formatted = if prior.is_null() {
            Value::Null
        } else {
            Value::String(
                currency
                    .format(prior.as_i64().ok_or(Rejected)?, false, false)
                    .ok_or(Rejected)?,
            )
        };
        return Ok(Some(
            json!({"revision":p["revision"],"month":month,"currency":code,"category":p["category"],"digits":currency.digits,"budgetMinor":prior,"spentMinor":spent,"formattedBudget":formatted,"formattedSpent":currency.format(spent,false,false).ok_or(Rejected)?}),
        ));
    }
    Ok(Report::new(p, s, currency.digits).and_then(|r| r.native_display(currency)))
}
impl OrdinaryFinanceOwner {
    fn remove_direct_budget(
        &mut self, request: &Value, cipher: [u8;32],
    ) -> Result<Value, FinancePublicationError> {
        let state = self.cold_state(Some(Some(cipher)))?;
        if state.is_null() || state["revision"] != request["revision"] { return Err(Stale); }
        let receipt = self.remove_budget(request,cipher)?;
        self.confirm_direct_publication(&receipt,|plain,_|{
            if !prior_budget(Some(plain),request)?.is_null() { return None; }
            Some(json!({"revision":receipt["revision"],"month":request["month"],"currency":request["currency"],"category":request["category"],"amountMinor":null}))
        })
    }

    fn direct_budget(
        &mut self,
        p: &Value,
        currency: OrdinaryCurrency,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let state = self.cold_state(None)?;
        if state.is_null() {
            return Ok(None);
        }
        let prior = p.get("expectedMinor").ok_or(Stale)?;
        if state["revision"] != p["revision"]
            || !p["amount"]
                .as_str()
                .is_some_and(|s| s.encode_utf16().count() <= 80)
            || !(prior.is_null()
                || prior
                    .as_i64()
                    .is_some_and(|n| n.unsigned_abs() <= 9_007_199_254_740_991))
        {
            return Err(Stale);
        }
        let basis = self.cold_state.as_ref().ok_or(Rejected)?.cipher;
        let receipt = self.set_budget(p, basis, currency.digits)?;
        let result=self.confirm_direct_publication(&receipt,|plain,_|{
            let amount=receipt["amountMinor"].as_i64()?;
            if prior_budget(Some(plain),p)?!=amount{return None;}
            Some(json!({"revision":receipt["revision"],"month":p["month"],"currency":p["currency"],"category":p["category"],"amountMinor":amount,"formattedAmount":currency.format(amount,false,false)?}))
        })?;
        self.reviews = Default::default();
        self.forget_import();
        Ok(Some(result))
    }
}
