//! Serialized ordinary Finance request lane. The native profile owner retains
//! the fixed directory and performs ciphertext publication and DPAPI key work.
use super::*;
use musebench_core::finance::ordinary_question;
use std::collections::HashSet;
#[path = "ordinary_finance_file_actor.rs"]
mod file;
#[path = "ordinary_finance_import_actor.rs"]
mod import;
use musebench_core::finance::ordinary_insights as insights;
#[path = "ordinary_finance_protection.rs"]
mod protection;
pub(crate) use file::FilePreview;
pub struct FinanceTicket(Receiver<Result<Value, HostError>>);
impl FinanceTicket {
    pub fn poll(&self) -> Option<Result<Value, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn finance_request(&self, params: Value) -> Result<FinanceTicket, HostError> {
        let operation = params
            .get("operation")
            .and_then(Value::as_str)
            .ok_or(HostError::Rejected)?;
        if !matches!(
            operation,
            "state"
                | "preview"
                | "transactions"
                | "commit"
                | "overview"
                | "question"
                | "budgetReview"
                | "budgetSet"
                | "sources"
                | "removeSource"
                | "clearReview"
                | "clearCancel"
                | "clearLocal"
        ) || serde_json::to_vec(&params)
            .map_err(|_| HostError::Rejected)?
            .len()
            > 65536
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::Finance(params, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(FinanceTicket(rx))
    }
}
fn hash(value: &Value) -> Result<[u8; 32], HostError> {
    let s = value.as_str().ok_or(HostError::UnknownOutcome)?;
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(HostError::UnknownOutcome);
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| HostError::UnknownOutcome)?;
    }
    Ok(out)
}
fn exact(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
impl Lane {
    pub(super) fn finance(&mut self, params: Value, deadline: Instant) -> Result<Value, HostError> {
        self.finance_with_csv(params, deadline, None)
    }
    fn finance_with_csv(
        &mut self,
        params: Value,
        deadline: Instant,
        file_csv: Option<&str>,
    ) -> Result<Value, HostError> {
        if !self.worker.finance_available() || self.late_work.is_some() {
            return Err(HostError::Rejected);
        }
        if Instant::now()>=deadline{return Err(HostError::Rejected);}
        use musebench_platform::ordinary_profile::FinancePublicationError;
        let at=chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true);
        match self.worker.finance_direct(&params,file_csv,&at) {
            Ok(Some(result))=>return Ok(result),
            Ok(None)=>(),
            Err(FinancePublicationError::Stale)=>return Err(HostError::Stale),
            Err(FinancePublicationError::Rejected)=>return Err(HostError::Rejected),
            Err(FinancePublicationError::Unknown)=>return Err(HostError::UnknownOutcome),
        }
        let mutation = params["operation"] == "commit"
            || params["operation"] == "budgetSet"
            || params["operation"] == "removeSource"
            || params["operation"] == "clearLocal";
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("ordinary-finance-{}", self.sequence);
        let mut envelope = json!({"protocol":1,"kind":"ordinary-finance-request","generation":self.generation,"requestId":request_id,"params":params});
        let read_insights = matches!(params["operation"].as_str(), Some("overview" | "question"));
        if read_insights {
            envelope["nativeInsights"] = json!(true);
        }
        if params["operation"] == "state" {
            envelope["nativeState"] = json!(true);
        }
        let parsed_csv = match params["operation"].as_str() {
            Some("preview") => Some((params["text"].as_str().ok_or(HostError::Rejected)?, &params)),
            Some("filePreview") => {let text=file_csv.ok_or(HostError::Rejected)?;Some((text.strip_prefix('\u{feff}').unwrap_or(text), &params))},
            _ => None,
        };
        if parsed_csv.is_some() {
            envelope["nativePreview"] = json!(true);
        }
        if params["operation"] == "transactions" {
            envelope["nativeActivity"] = json!(true);
            envelope["nativePage"] = json!(true);
        }
        if matches!(
            params["operation"].as_str(),
            Some("preview" | "filePreview" | "commit")
        ) {
            envelope["nativeImport"] = json!(true);
        }
        if matches!(
            params["operation"].as_str(),
            Some("preview" | "csvBegin" | "filePreview")
        ) {
            self.worker.finance_forget_import();
        }
        if self.worker.finance_source_needs_basis(){envelope["nativeBasis"]=json!(true);}
        if self.worker.finance_source_reviewed(){envelope["nativeSourcesReviewed"]=json!(true);}
        if let Some(review)=self.worker.finance_import_handoff(){envelope["nativeCsvReview"]=review;}
        let frame = Zeroizing::new(encode_frame(&envelope)?);
        if self.worker.write_frame(&frame, deadline).is_err() {
            if mutation {
                self.worker.finance_fence_unknown();
            }
            return Err(HostError::UnknownOutcome);
        }
        self.worker.finance_source_started();
        let mut seen = HashSet::new();
        let mut summarized = false;
        let mut report: Option<insights::Report> = None;
        let mut insights_result = None;
        let mut page_receipt = None;
        let mut state_receipt = None;
        let mut activity_receipt = None;
        let mut handed_off = false;
        let mut csv_receipt = None;
        let mut question_summary = None;
        let mut write_requested = false;
        let mut write_receipt = None;
        let mut incoming = Zeroizing::new(Vec::new());
        let result = (|| loop {
            let mut value = self.receive(deadline)?;
            match value["kind"].as_str() {
                Some("ordinary-finance-insights") => {
                    let p = &value["params"];
                    if !read_insights
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-insights-result","generation":self.generation,"requestId":request_id});
                    match p["phase"].as_str() {
                        Some("calculate")
                            if !summarized
                                && (exact(p, &["phase", "today", "digits"])
                                    || exact(
                                        p,
                                        &["phase", "today", "digits", "expectedSha256"],
                                    )) =>
                        {
                            summarized = true;
                            let expected = match p.get("expectedSha256") {
                                None => None,
                                Some(v) if v.is_null() => Some(None),
                                Some(v) => Some(Some(hash(v)?)),
                            };
                            let today = p["today"].as_str().ok_or(HostError::UnknownOutcome)?;
                            let digits = p["digits"]
                                .as_u64()
                                .filter(|n| *n <= 20)
                                .ok_or(HostError::UnknownOutcome)?
                                as u8;
                            use musebench_platform::ordinary_profile::FinancePublicationError::*;
                            match self
                                .worker
                                .finance_cold_insights(&params, expected, today, digits)
                            {
                                Ok(v) if v.is_null() => {
                                    insights_result = Some(Value::Null);
                                    reply["result"] = Value::Null;
                                }
                                Ok(v) => {
                                    let next = insights::Report::new(&params, v, digits)
                                        .ok_or(HostError::UnknownOutcome)?;
                                    reply["result"] = next.plan();
                                    report = Some(next);
                                }
                                Err(Stale) => reply["error"] = json!("stale"),
                                Err(Rejected | Unknown) => reply["error"] = json!("unavailable"),
                            }
                        }
                        Some("display") if exact(p, &["phase", "formatted"]) => {
                            let result = report
                                .take()
                                .and_then(|r| r.display(&p["formatted"]))
                                .ok_or(HostError::UnknownOutcome)?;
                            insights_result = Some(result.clone());
                            reply["result"] = result;
                        }
                        _ => return Err(HostError::UnknownOutcome),
                    }
                    self.worker
                        .write_frame(&Zeroizing::new(encode_frame(&reply)?), deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-state") => {
                    let p = &value["params"];
                    if !exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "params"],
                    ) || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let expected = match p.get("expectedSha256") {
                        None => None,
                        Some(v) if v.is_null() => Some(None),
                        Some(v) => Some(Some(hash(v)?)),
                    };
                    let decision = match p["phase"].as_str() {
                        Some("activity")
                            if params["operation"] == "transactions"
                                && activity_receipt.is_none()
                                && (exact(p, &["phase", "nativeOrder"])
                                    || exact(p, &["phase", "nativeOrder", "expectedSha256"])) =>
                        {
                            let order = p["nativeOrder"]
                                .as_bool()
                                .ok_or(HostError::UnknownOutcome)?;
                            self.worker
                                .finance_cold_activity(&params, expected, order)
                                .inspect(|v| activity_receipt = Some(v.clone()))
                        }
                        Some("read")
                            if params["operation"] == "state"
                                && state_receipt.is_none()
                                && (exact(p, &["phase"])
                                    || exact(p, &["phase", "expectedSha256"])) =>
                        {
                            self.worker
                                .finance_cold_state(expected)
                                .inspect(|v| state_receipt = Some(v.clone()))
                        }
                        Some("handoff")
                            if !handed_off && exact(p, &["phase", "expectedSha256"]) =>
                        {
                            handed_off = true;
                            self.worker
                                .finance_take_cold_basis(expected.ok_or(HostError::UnknownOutcome)?)
                                .map(|_| json!(true))
                        }
                        _ => return Err(HostError::UnknownOutcome),
                    };
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-state-result","generation":self.generation,"requestId":request_id});
                    use musebench_platform::ordinary_profile::FinancePublicationError::*;
                    match decision {
                        Ok(v) => reply["result"] = v,
                        Err(Stale) => reply["error"] = json!("stale"),
                        Err(Unknown | Rejected) => reply["error"] = json!("unavailable"),
                    }
                    self.worker
                        .write_frame(&Zeroizing::new(encode_frame(&reply)?), deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-preview") => {
                    let (text, options) = parsed_csv.ok_or(HostError::UnknownOutcome)?;
                    let input = &value["params"];
                    if csv_receipt.is_some()
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                        || !exact(input, &["expectedSha256", "revision", "digits"])
                        || params["operation"] == "filePreview"
                            && input["revision"] != params["revision"]
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let expected = if input["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&input["expectedSha256"])?)
                    };
                    let revision = input["revision"]
                        .as_u64()
                        .ok_or(HostError::UnknownOutcome)?;
                    let digits = input["digits"]
                        .as_u64()
                        .filter(|n| *n <= 20)
                        .ok_or(HostError::UnknownOutcome)? as u8;
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-preview-result","generation":self.generation,"requestId":request_id});
                    use musebench_platform::ordinary_profile::FinancePublicationError::*;
                    match self
                        .worker
                        .finance_preview_import(text, options, revision, expected, digits)
                    {
                        Ok(review) => {
                            csv_receipt = Some((review["proof"].clone(), review["sample"].clone()));
                            reply["result"] = review;
                        }
                        Err(Stale) => reply["error"] = json!("stale"),
                        Err(Rejected) => reply["error"] = json!("rejected"),
                        Err(Unknown) => reply["error"] = json!("unavailable"),
                    }
                    self.worker
                        .write_frame(&Zeroizing::new(encode_frame(&reply)?), deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-transactions") => {
                    let input = &value["params"];
                    if params["operation"] != "transactions"
                        || activity_receipt.as_ref() != Some(&Value::Null)
                        || page_receipt.is_some()
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                        || !exact(input, &["expectedSha256", "order"])
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let expected = if input["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&input["expectedSha256"])?)
                    };
                    let order = if input["order"].is_null() {
                        None
                    } else {
                        Some(
                            input["order"]
                                .as_str()
                                .filter(|s| s.len() <= 66_668)
                                .ok_or(HostError::UnknownOutcome)?,
                        )
                    };
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-transactions-result","generation":self.generation,"requestId":request_id});
                    use musebench_platform::ordinary_profile::FinancePublicationError::*;
                    match self
                        .worker
                        .finance_transaction_page(&params, expected, order)
                    {
                        Ok(page) => {
                            page_receipt = Some(page.clone());
                            reply["result"] = page;
                        }
                        Err(Stale) => reply["error"] = json!("stale"),
                        Err(Rejected | Unknown) => reply["error"] = json!("unavailable"),
                    }
                    self.worker
                        .write_frame(&Zeroizing::new(encode_frame(&reply)?), deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-import") => {
                    if params["operation"] != "commit"
                        || write_requested
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let input = &value["params"];
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-import-result","generation":self.generation,"requestId":request_id});
                    match input["phase"].as_str() {
                        Some("chunk") => {
                            reply["result"] = import::accept_chunk(input, &mut incoming)?
                        }
                        Some("publish") if exact(input, &["phase", "expectedSha256", "at"]) => {
                            write_requested = true;
                            let expected = if input["expectedSha256"].is_null() {
                                None
                            } else {
                                Some(hash(&input["expectedSha256"])?)
                            };
                            let at = input["at"].as_str().ok_or(HostError::UnknownOutcome)?;
                            use musebench_platform::ordinary_profile::FinancePublicationError::*;
                            match self
                                .worker
                                .finance_commit_import(&params, expected, &incoming, at)
                            {
                                Ok(receipt) => {
                                    write_receipt = Some(receipt.clone());
                                    reply["result"] = receipt;
                                }
                                Err(Rejected) => reply["error"] = json!("rejected"),
                                Err(Stale) => reply["error"] = json!("stale"),
                                Err(Unknown) => reply["error"] = json!("unknown"),
                            }
                        }
                        _ => return Err(HostError::UnknownOutcome),
                    }
                    self.worker
                        .write_frame(&Zeroizing::new(encode_frame(&reply)?), deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some(kind @ ("ordinary-finance-budget" | "ordinary-finance-removal")) => {
                    let budget = kind == "ordinary-finance-budget";
                    let scope = if budget {
                        params["operation"] == "budgetSet"
                    } else {
                        matches!(
                            params["operation"].as_str(),
                            Some("clearLocal" | "removeSource")
                        )
                    };
                    let keys: &[&str] = if budget {
                        &["expectedSha256", "digits"]
                    } else {
                        &["expectedSha256"]
                    };
                    if write_requested
                        || !scope
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                        || !exact(&value["params"], keys)
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    write_requested = true;
                    let p = &value["params"];
                    let expected = if p["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&p["expectedSha256"])?)
                    };
                    let mutation = if budget {
                        let digits = p["digits"]
                            .as_u64()
                            .filter(|v| *v <= 20)
                            .ok_or(HostError::UnknownOutcome)?
                            as u8;
                        self.worker.finance_budget(&params, expected, digits)
                    } else {
                        self.worker.finance_remove_local(&params, expected)
                    };
                    let mut reply = json!({"protocol":1,"kind":format!("{kind}-result"),"generation":self.generation,"requestId":request_id});
                    use musebench_platform::ordinary_profile::FinancePublicationError::*;
                    match mutation {
                        Ok(receipt) => {
                            write_receipt = Some(receipt.clone());
                            reply["result"] = receipt;
                        }
                        Err(Rejected) => reply["error"] = json!("rejected"),
                        Err(Stale) => reply["error"] = json!("stale"),
                        Err(Unknown) => reply["error"] = json!("unknown"),
                    }
                    let response = Zeroizing::new(encode_frame(&reply)?);
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-summary") => {
                    let input = &value["params"];
                    if summarized
                        || !matches!(
                            params["operation"].as_str(),
                            Some("overview" | "question" | "budgetReview")
                        )
                        || !exact(
                            &value,
                            &["protocol", "kind", "generation", "requestId", "params"],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                        || !exact(input, &["expectedSha256", "today", "digits"])
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    summarized = true;
                    let digest = if input["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&input["expectedSha256"])?)
                    };
                    let today = input["today"].as_str().ok_or(HostError::UnknownOutcome)?;
                    let digits = input["digits"]
                        .as_u64()
                        .filter(|n| *n <= 20)
                        .ok_or(HostError::UnknownOutcome)? as u8;
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-summary-result","generation":self.generation,"requestId":request_id});
                    match self.worker.finance_summary(&params, digest, today, digits) {
                        Ok(summary) => {
                            if params["operation"] == "question" && !summary.is_null() {
                                question_summary = Some((summary.clone(), digits));
                            }
                            reply["summary"] = summary;
                        }
                        Err(musebench_platform::ordinary_profile::FinanceSummaryError::Stale) => reply["error"] = json!("stale"),
                        Err(_) => reply["error"] = json!("unavailable"),
                    }
                    let response = Zeroizing::new(encode_frame(&reply)?);
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-answer") => {
                    if !exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "formatted"],
                    ) || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let (summary, digits) =
                        question_summary.take().ok_or(HostError::UnknownOutcome)?;
                    let topic = params["topic"].as_str().ok_or(HostError::UnknownOutcome)?;
                    let result =
                        ordinary_question::compose(summary, topic, digits, &value["formatted"]);
                    let mut reply = json!({"protocol":1,"kind":"ordinary-finance-answer-result","generation":self.generation,"requestId":request_id});
                    if let Some(result) = result {
                        reply["result"] = result;
                    } else {
                        reply["error"] = json!("unavailable");
                    }
                    let response = Zeroizing::new(encode_frame(&reply)?);
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("finance.protection.request") => {
                    let key_id = value["requestId"]
                        .as_str()
                        .ok_or(HostError::UnknownOutcome)?
                        .to_owned();
                    if seen.len() >= 16 || !seen.insert(key_id) {
                        return Err(HostError::UnknownOutcome);
                    }
                    let response = protection::response(&mut value, &self.generation, &request_id)?;
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-finance-response") => {
                    if value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != request_id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "result"],
                    ) {
                        if read_insights {
                            let result =
                                insights_result.as_ref().ok_or(HostError::UnknownOutcome)?;
                            if !result.is_null() && result != &value["result"] {
                                return Err(HostError::UnknownOutcome);
                            }
                        }
                        if params["operation"] == "state" {
                            let native = state_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            if !native.is_null() && native != &value["result"] {
                                return Err(HostError::UnknownOutcome);
                            }
                        }
                        if params["operation"] == "transactions" {
                            let result = &value["result"];
                            let activity =
                                activity_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            if !activity.is_null() {
                                if !exact(
                                    result,
                                    &["revision", "rows", "nextCursor", "total", "filter"],
                                ) || ["revision", "filter", "nextCursor", "total"]
                                    .iter()
                                    .any(|k| result[*k] != activity[*k])
                                    || !import::matches_sample(&result["rows"], &activity["rows"])
                                {
                                    return Err(HostError::UnknownOutcome);
                                }
                            } else {
                                let page =
                                    page_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                                if !page.is_null()
                                    && (!exact(
                                        result,
                                        &["revision", "rows", "nextCursor", "total", "filter"],
                                    ) || result["revision"] != params["revision"]
                                        || result["total"] != page["total"]
                                        || result["nextCursor"] != page["nextCursor"]
                                        || result["rows"].as_array().map(Vec::len)
                                            != page["indices"].as_array().map(Vec::len))
                                {
                                    return Err(HostError::UnknownOutcome);
                                }
                            }
                        }
                        if params["operation"] == "budgetSet" {
                            let receipt =
                                write_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            let result = &value["result"];
                            if !exact(
                                result,
                                &[
                                    "revision",
                                    "amountMinor",
                                    "month",
                                    "currency",
                                    "category",
                                    "formattedAmount",
                                ],
                            ) || result["revision"] != receipt["revision"]
                                || result["amountMinor"] != receipt["amountMinor"]
                                || ["month", "currency", "category"]
                                    .iter()
                                    .any(|key| result[*key] != params[*key])
                                || !result["formattedAmount"]
                                    .as_str()
                                    .is_some_and(|s| !s.is_empty() && s.len() <= 128)
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                        }
                        if matches!(
                            params["operation"].as_str(),
                            Some("clearLocal" | "removeSource")
                        ) {
                            let receipt =
                                write_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            let result = &value["result"];
                            if [
                                "revision",
                                "sourceCount",
                                "accountCount",
                                "transactionCount",
                            ]
                            .iter()
                            .any(|k| result[*k] != receipt[*k])
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                            if params["operation"] == "clearLocal" {
                                if result["reviewId"] != params["reviewId"]
                                    || result["selection"] != params["selection"]
                                    || result["budgetCount"] != 0
                                    || [
                                        "sourceCount",
                                        "accountCount",
                                        "transactionCount",
                                        "budgetCount",
                                    ]
                                    .iter()
                                    .any(|k| result["cleared"][*k] != params[*k])
                                {
                                    return Err(HostError::UnknownOutcome);
                                }
                            } else if result["removed"]["id"] != params["itemId"]
                                || result["removed"]["accountCount"] != params["accountCount"]
                                || result["removed"]["transactionCount"]
                                    != params["transactionCount"]
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                        }
                        if matches!(
                            params["operation"].as_str(),
                            Some("preview" | "filePreview")
                        ) {
                            let proof = import::take_proof(&mut value["result"], &params)?;
                            let (reviewed, samples) =
                                csv_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            if &proof != reviewed
                                || !import::matches_sample(
                                    &value["result"]["preview"]["sample"],
                                    samples,
                                )
                            {
                                self.worker.finance_forget_import();
                                return Err(HostError::UnknownOutcome);
                            }
                            self.worker
                                .finance_remember_import(proof)
                                .map_err(|_| HostError::UnknownOutcome)?;
                        }
                        if params["operation"] == "commit" {
                            let receipt =
                                write_receipt.as_ref().ok_or(HostError::UnknownOutcome)?;
                            let keys = ["revision", "transactionCount", "added", "duplicates"];
                            if !exact(&value["result"], &keys)
                                || keys.iter().any(|k| value["result"][*k] != receipt[*k])
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                        }
                        if matches!(
                            params["operation"].as_str(),
                            Some("budgetSet" | "clearLocal" | "removeSource")
                        ) {
                            self.worker.finance_forget_import();
                        }
                        if question_summary.is_some()
                            || (matches!(
                                params["operation"].as_str(),
                                Some("overview" | "question" | "budgetReview")
                            ) && !summarized)
                        {
                            return Err(HostError::UnknownOutcome);
                        }
                        return Ok(value["result"].take());
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "error"],
                    ) && exact(&value["error"], &["code"])
                    {
                        if write_receipt.is_some() {
                            return Err(HostError::UnknownOutcome);
                        }
                        return match value["error"]["code"].as_str() {
                            Some("rejected" | "unavailable") => Err(HostError::Rejected),
                            Some("stale") => Err(HostError::Stale),
                            _ => Err(HostError::UnknownOutcome),
                        };
                    }
                    return Err(HostError::UnknownOutcome);
                }
                _ => return Err(HostError::UnknownOutcome),
            }
        })();
        if result.is_err() && parsed_csv.is_some() {
            self.worker.finance_forget_import();
        }
        if mutation && matches!(result, Err(HostError::UnknownOutcome)) {
            self.worker.finance_fence_unknown();
        }
        result
    }
}
