//! Decode only the protocol responses supported by deferred Code content.
use musebench_core::code_protocol::{CodeData, CodeMethod, CodeResult};

pub(super) fn hydrated_result(method: CodeMethod, value: serde_json::Value) -> Option<CodeResult> {
    match method {
        CodeMethod::CodePromptsRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodePromptsRead(CodeData::Inline(v))),
        CodeMethod::CodeTaskSelect => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeTaskSelect),
        CodeMethod::CodeDraftSave => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeDraftSave),
        CodeMethod::CodeDraftTransfer => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeDraftTransfer),
        CodeMethod::CodePromptsPark => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodePromptsPark),
        CodeMethod::CodePromptsRestore => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodePromptsRestore),
        CodeMethod::CodePromptsRemove => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodePromptsRemove),
        CodeMethod::CodeTaskRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeTaskRead(CodeData::Inline(v))),
        CodeMethod::CodeContextInspect => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeContextInspect(CodeData::Inline(v))),
        CodeMethod::CodeHistoryFind => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeHistoryFind(CodeData::Inline(v))),
        CodeMethod::CodeChatsSearch => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeChatsSearch(CodeData::Inline(v))),
        CodeMethod::CodeImportPrepare => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeImportPrepare),
        CodeMethod::CodeImportRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeImportRead(CodeData::Inline(v))),
        CodeMethod::CodeImportSearch => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeImportSearch(CodeData::Inline(v))),
        CodeMethod::CodeImportConfirm => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeImportConfirm),
        CodeMethod::CodeImageImport => serde_json::from_value(value)
            .ok()
            .map(CodeResult::CodeImageImport),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn hydration_rejects_unsupported_methods_and_invalid_payloads() {
    assert!(hydrated_result(CodeMethod::StateAck, serde_json::Value::Null).is_none());
    assert!(hydrated_result(CodeMethod::CodeTaskRead, serde_json::Value::Null).is_none());
}
