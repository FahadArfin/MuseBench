use super::*;
use musebench_bridge::msp_handshake::Handshake;
use musebench_platform::{
    process::{CatalogIo, ProcessError},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::Arc;

pub(super) struct CatalogRequest {
    pub image: Arc<VerifiedMuseExecutable>,
    pub params: OrdinaryCodeRuntimeModelsParams,
}

impl OrdinaryCodeActor {
    pub(crate) fn refresh_selected_models(
        &self,
        image: Arc<VerifiedMuseExecutable>,
        target: Target,
        selection: String,
    ) -> Result<OrdinaryTicket, HostError> {
        if target.task_id.is_none() || !image.is_current_for(&selection) {
            return Err(HostError::Stale);
        }
        let params = OrdinaryCodeRuntimeModelsParams {
            target: OrdinaryCodeRuntimeModelsParamsTarget {
                project_id: target.project_id,
                task_id: target.task_id,
            },
            expected: OrdinaryCodeRuntimeModelsParamsExpected { selection },
        };
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ModelCatalog(
                CatalogRequest { image, params },
                reply,
            ))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(ticket))
    }
}

// A read never opens a session. The selected executable, project, CLI home,
// allowed outbound messages, timeout and process tree belong to the OS owner.
fn exchange(io: &mut CatalogIo<'_>) -> Result<(Handshake, Value, Value), ProcessError> {
    let (protocol, catalog) = io.read_model_catalog()?;
    let projection = catalog
        .code_projection()
        .map_err(|_| ProcessError::Rejected)?;
    let raw = serde_json::to_value(catalog).map_err(|_| ProcessError::Rejected)?;
    Ok((protocol, raw, projection))
}

impl Lane {
    pub(super) fn finish_catalog_read(
        &mut self,
        request: &OrdinaryCodeRequest,
        image: &VerifiedMuseExecutable,
        frame: Value,
        deadline: Instant,
    ) -> Result<(Value, Option<Value>), HostError> {
        let OrdinaryCodeOperation::CodeRuntimeModels(input) = &request.operation else {
            return Err(HostError::UnknownOutcome);
        };
        if frame["kind"] == "response" {
            return Ok((frame, None));
        }
        let scope = &frame["params"];
        if frame["protocol"] != 1
            || frame["kind"] != "ordinary-model-catalog-read"
            || frame["generation"] != self.generation
            || frame["requestId"] != request.request_id
            || frame.as_object().is_none_or(|o| o.len() != 5)
            || scope
                .as_object()
                .is_none_or(|o| o.len() != if o.contains_key("sessionId") { 5 } else { 4 })
            || scope["selection"] != input.expected.selection
            || scope["projectId"] != input.target.project_id
            || scope["taskId"].as_str() != input.target.task_id.as_deref()
            || input.target.task_id.is_none()
        {
            return Err(HostError::UnknownOutcome);
        }
        let root = scope["root"].as_str().ok_or(HostError::UnknownOutcome)?;
        let read = if self.exec_sessions.catalog_owner(&self.worker, scope) {
            self.worker.read_selected_model_catalog(
                image,
                &input.expected.selection,
                root,
                deadline,
                exchange,
            )
        } else {
            Err(ProcessError::Rejected)
        };
        let mut expected = None;
        let result = match read {
            Ok((mut protocol, raw, projection)) => {
                // The process owner has already observed both EOFs, normal exit and no live descendants.
                protocol
                    .eof()
                    .and_then(|_| protocol.finish(true))
                    .map_err(|_| HostError::UnknownOutcome)?;
                expected = Some(projection);
                let mut confirmed = scope.clone();
                confirmed["catalog"] = raw;
                confirmed
            }
            Err(ProcessError::CleanupUnknown | ProcessError::Disconnected) => {
                return Err(HostError::UnknownOutcome);
            }
            Err(_) => json!("stale"),
        };
        let mut reply = json!({"protocol":1,"kind":"ordinary-model-catalog-result","generation":self.generation,"requestId":request.request_id,"result":result});
        let body = match encode_frame(&reply) {
            Ok(bytes) => bytes,
            Err(HostError::Rejected) => {
                expected = None;
                reply["result"] = json!("stale");
                encode_frame(&reply)?
            }
            Err(error) => return Err(error),
        };
        self.worker
            .write_frame(&Zeroizing::new(body), deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        Ok((self.receive(deadline)?, expected))
    }
}

pub(super) fn catalog_receipt_matches(
    response: &OrdinaryCodeResponse,
    expected: Option<&Value>,
) -> bool {
    if response.error.is_some() {
        return true;
    }
    let Some(OrdinaryCodeResult::CodeRuntimeModels(receipt)) = &response.result else {
        return false;
    };
    if !matches!(receipt.outcome, OrdinaryCodeOutcome::Applied) {
        return true;
    }
    let Some(OrdinaryCodeData::Inline(value)) = &receipt.value else {
        return false;
    };
    let OrdinaryCodeData::Inline(rows) = &value.catalog.models else {
        return false;
    };
    if value.catalog.status.is_some()
        || value.catalog.reason.is_some()
        || value.catalog.updated_at.is_some()
    {
        return false;
    }
    let Ok(rows) = serde_json::to_value(rows) else {
        return false;
    };
    expected.is_some_and(|v| {
        v["source"].as_str() == value.catalog.source.as_deref() && v["models"] == rows
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_bridge::msp_models::ModelCatalog;

    #[test]
    fn catalog_receipt_binds_visible_models_to_the_selected_provider_result() {
        let row = json!({"modelId":"muse-wonder-1.3-contributor","displayLabel":"","description":"試験","providerId":"meta",
            "profileId":null,"cost":null,"contextLimit":8192,"outputLimit":null,"releaseDate":null,"isActive":true,
            "isDefault":true,"variants":["high","low","high"],"defaultReasoningEffort":"high"});
        let mut foreign = row.clone();
        foreign["providerId"] = json!("other");
        let raw: ModelCatalog = serde_json::from_value(
            json!({"providerId":"meta","profileId":null,"source":"providerCatalog",
            "models":[foreign,row.clone(),row]}),
        )
        .unwrap();
        let expected = raw.code_projection().unwrap();
        let mut public = json!({"protocol":2,"generation":"g","kind":"response","requestId":"req","method":"code.runtime.models",
            "result":{"operationId":"req","method":"code.runtime.models","target":{"projectId":"project","taskId":"task"},
            "outcome":"applied","stateRevision":"1","value":{"catalog":{"source":"providerCatalog","models":[{
                "id":"muse-wonder-1.3-contributor","label":"Muse Wonder 1.3 · Contributor","description":"試験","efforts":["high","low"],
                "defaultEffort":"high","isDefault":true,"contextLimit":8192}]}}}});
        let read = |v: &Value| OrdinaryCodeResponse::from_value(v.clone()).unwrap();
        assert!(catalog_receipt_matches(&read(&public), Some(&expected)));
        assert!(!catalog_receipt_matches(&read(&public), None));
        public["result"]["value"]["catalog"]["models"][0]["contextLimit"] = json!(16384);
        assert!(!catalog_receipt_matches(&read(&public), Some(&expected)));
    }
}
