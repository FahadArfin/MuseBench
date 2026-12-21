//! Request/result binding after strict DTO deserialization. This module does not
//! dispatch anything: every method is enumerated and only its existing receipt
//! fields are compared. New IDs and post-operation revisions are not confused
//! with request preconditions. Opaque content is retained for its bounded reader.
use musebench_core::{
    code_protocol::{CodeMethod, CodeRequest, CodeResponse},
    protocol::Revision,
};
use serde_json::{json, Value};
fn eq(a: &Value, b: &Value, fields: &[&str]) -> bool {
    fields
        .iter()
        .all(|key| a.get(*key).is_some() && a.get(*key) == b.get(*key))
}
fn alias(a: &Value, field: &str, b: &Value, path: &str) -> bool {
    a.get(field).is_some() && a.get(field) == b.pointer(path)
}
fn task(a: &Value, p: &Value) -> bool {
    let expected = p
        .get("taskId")
        .or_else(|| p.pointer("/target/taskId"))
        .or_else(|| p.pointer("/owner/taskId"));
    a.get("taskId").is_some() && a.get("taskId") == expected
}
fn project(a: &Value, p: &Value) -> bool {
    let expected = p
        .get("projectId")
        .or_else(|| p.pointer("/target/projectId"))
        .or_else(|| p.pointer("/owner/projectId"));
    a.get("projectId").is_some() && a.get("projectId") == expected
}
fn literal(a: &Value, key: &str, v: Value) -> bool {
    a.get(key) == Some(&v)
}
fn optional_eq(a: &Value, p: &Value, key: &str) -> bool {
    p.get(key).is_none_or(|v| a.get(key) == Some(v))
}
fn identifier(a: &Value, key: &str) -> bool {
    a.get(key)
        .and_then(Value::as_str)
        .is_some_and(musebench_core::protocol::valid_identifier)
}
fn text(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    let Some(expected) = b.as_str() else {
        return false;
    };
    // A retained string is read separately; validate its declared shape and size.
    a["kind"] == "contentRef"
        && a["encoding"] == "utf8"
        && a["bytes"].as_u64() == Some(expected.len() as u64)
        && a["characters"].as_u64() == Some(expected.encode_utf16().count() as u64)
}
fn text_trim(a: &Value, p: &Value, key: &str) -> bool {
    p.get(key)
        .and_then(Value::as_str)
        .is_some_and(|s| text(&a[key], &json!(s.trim())))
}
fn rows(value: &Value, check: impl Fn(&Value) -> bool) -> bool {
    // An opaque collection has no exposed rows to misattribute. Its signed body
    // reference must be resolved through messageText.read before consuming rows.
    value["kind"] == "contentRef" || value.as_array().is_some_and(|rows| rows.iter().all(check))
}
// A projected draft collection may expose exact siblings while retaining a
// nested JSON list. This is provisional transport correlation only: the owner
// must hydrate the original receipt and compare the complete draft later.
fn draft_projected_value(actual: &Value, expected: &Value) -> bool {
    if actual == expected {
        return true;
    }
    if actual["kind"] == "contentRef" {
        if expected.is_string() {
            return text(actual, expected);
        }
        let Some(rows) = expected.as_array() else {
            return false;
        };
        // Reuse the portable ECMAScript formatter: serde's f64 rendering can
        // differ from JSON.stringify for integral and exponential coordinates.
        return actual["encoding"] == "json"
            && actual["records"].as_u64() == Some(rows.len() as u64)
            && musebench_core::work::json::js_json_utf8_len(expected)
                .is_ok_and(|bytes| actual["bytes"].as_u64() == Some(bytes as u64))
            && musebench_core::work::json::js_json_utf16_len(expected)
                .is_ok_and(|characters| actual["characters"].as_u64() == Some(characters as u64));
    }
    match (actual, expected) {
        (Value::Array(actual), Value::Array(expected)) => {
            actual.len() == expected.len()
                && actual
                    .iter()
                    .zip(expected)
                    .all(|(a, e)| draft_projected_value(a, e))
        }
        (Value::Object(actual), Value::Object(expected)) => {
            actual.len() == expected.len()
                && expected.iter().all(|(key, expected)| {
                    actual
                        .get(key)
                        .is_some_and(|actual| draft_projected_value(actual, expected))
                })
        }
        _ => false,
    }
}
fn draft_matches(draft: &Value, expected: &Value) -> bool {
    let empty = expected["text"] == ""
        && ["files", "images", "annotations"].iter().all(|key| {
            expected[*key].is_null() || expected[*key].as_array().is_some_and(Vec::is_empty)
        });
    if draft.is_null() {
        return empty;
    }
    // Canonicalize only the declared draft DTO: its optional nested image and
    // annotation fields serialize as null, whereas request Option fields omit.
    let collection = |key: &str| {
        expected
            .get(key)
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!([]))
    };
    let expected_draft = json!({"text":expected["text"],"mode":expected["mode"],"files":collection("files"),"images":collection("images"),"annotations":collection("annotations")});
    let Ok(expected_draft) =
        serde_json::from_value::<musebench_core::code_protocol::CodeDraft>(expected_draft)
            .and_then(serde_json::to_value)
    else {
        return false;
    };
    text(&draft["text"], &expected["text"])
        && draft["mode"] == expected["mode"]
        && ["files", "images", "annotations"]
            .iter()
            .all(|key| draft_projected_value(&draft[*key], &expected_draft[*key]))
}
fn source_file(v: &Value, p: &Value) -> bool {
    eq(v, p, &["path", "revision"]) && optional_eq(v, p, "checkpointId")
}
fn accepted(v: &Value) -> bool {
    v["status"] == "accepted" && identifier(v, "commandId")
}
fn child(v: &Value, p: &Value, action: &str) -> bool {
    task(v, p)
        && eq(v, p, &["sessionId", "itemId", "revision"])
        && v["action"] == action
        && accepted(v)
}
// These claims are correlation data, not authentication. Only the owned host
// verifies its HMAC. Decode a bounded base64url JSON payload without interpreting
// paths or commands, then compare the fixed fields the request already carries.
fn claims(token: &Value) -> Option<Value> {
    let token = token
        .as_str()?
        .strip_prefix("code-content:")
        .unwrap_or(token.as_str()?);
    if token.len() > 32768 {
        return None;
    }
    let (body, signature) = token.split_once('.')?;
    if signature.is_empty() || signature.contains('.') {
        return None;
    }
    let mut bytes = Vec::with_capacity(body.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in body.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(digit);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    if count >= 6 || bits != 0 {
        return None;
    }
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.is_object().then_some(value)
}
fn cursor_matches(
    cursor: &Value,
    generation: &str,
    owner: &Value,
    query: &Value,
    revision: &Value,
    offset: Option<u64>,
) -> bool {
    claims(cursor).is_some_and(|c| {
        c["generation"] == generation
            && c["owner"] == *owner
            && c["query"] == *query
            && c["revision"] == *revision
            && c["offset"]
                .as_u64()
                .is_some_and(|n| offset.is_none_or(|expected| n == expected))
    })
}
fn image_chunk(v: &Value, p: &Value, generation: &str) -> bool {
    if !alias(v, "imageId", p, "/image/id")
        || !alias(v, "mime", p, "/image/mime")
        || !alias(v, "totalBytes", p, "/image/bytes")
    {
        return false;
    }
    let (Some(offset), Some(total), Some(encoded)) = (
        v["offset"].as_u64(),
        v["totalBytes"].as_u64(),
        v["base64"].as_str(),
    ) else {
        return false;
    };
    let padding = encoded.bytes().rev().take_while(|c| *c == b'=').count();
    if padding > 2
        || encoded.len() % 4 != 0
        || encoded[..encoded.len() - padding]
            .bytes()
            .any(|c| !c.is_ascii_alphanumeric() && !b"+/".contains(&c))
    {
        return false;
    }
    let length = encoded.len() / 4 * 3 - padding;
    let Some(end) = offset.checked_add(length as u64) else {
        return false;
    };
    if length > 65536 || end > total || (length == 0 && end < total) {
        return false;
    }
    let query = json!(format!("image:{}", p["image"]["id"].as_str().unwrap_or("")));
    let current = if p["cursor"].is_null() {
        offset == 0
    } else {
        cursor_matches(
            &p["cursor"],
            generation,
            &p["projectId"],
            &query,
            &v["hash"],
            Some(offset),
        )
    };
    current
        && if v["nextCursor"].is_null() {
            end == total
        } else {
            end < total
                && cursor_matches(
                    &v["nextCursor"],
                    generation,
                    &p["projectId"],
                    &query,
                    &v["hash"],
                    Some(end),
                )
        }
}
fn content_chunk(v: &Value, p: &Value, generation: &str) -> bool {
    let Some(reference) = claims(&p["bodyRef"]) else {
        return false;
    };
    if reference["generation"] != generation
        || v["bodyRef"] != p["bodyRef"]
        || v["hash"] != reference["hash"]
    {
        return false;
    }
    let (Some(offset), Some(total), Some(text)) = (
        v["offset"].as_u64(),
        v["totalCharacters"].as_u64(),
        v["text"].as_str(),
    ) else {
        return false;
    };
    let Some(end) = offset.checked_add(text.encode_utf16().count() as u64) else {
        return false;
    };
    if text.is_empty() && end < total {
        return false;
    }
    let query = json!(format!(
        "content:{}",
        reference["key"].as_str().unwrap_or("")
    ));
    let current = if p["cursor"].is_null() {
        offset == 0
    } else {
        cursor_matches(
            &p["cursor"],
            generation,
            &reference["owner"],
            &query,
            &v["hash"],
            Some(offset),
        )
    };
    current
        && if v["nextCursor"].is_null() {
            end == total
        } else {
            end < total
                && cursor_matches(
                    &v["nextCursor"],
                    generation,
                    &reference["owner"],
                    &query,
                    &v["hash"],
                    Some(end),
                )
        }
}
fn history_page(v: &Value, p: &Value, generation: &str) -> bool {
    rows(&v["messages"], |row| {
        claims(&row["bodyRef"]).is_some_and(|body| {
            body["generation"] == generation
                && body["type"] == "body"
                && body["taskId"] == p["taskId"]
                && body["messageId"] == row["id"]
        })
    }) && (v["nextCursor"].is_null()
        || claims(&v["nextCursor"]).is_some_and(|next| {
            next["generation"] == generation
                && next["type"] == "history"
                && next["taskId"] == p["taskId"]
        }))
}
fn legacy_text_chunk(v: &Value, p: &Value, generation: &str) -> bool {
    let Some(body) = claims(&p["bodyRef"]) else {
        return false;
    };
    if body["generation"] != generation
        || body["type"] != "body"
        || v["recordRevision"] != body["recordRevision"]
    {
        return false;
    }
    let offset = if p["cursor"].is_null() {
        0
    } else {
        let Some(current) = claims(&p["cursor"]) else {
            return false;
        };
        if current["generation"] != generation
            || current["type"] != "text"
            || current["bodyRef"] != p["bodyRef"]
        {
            return false;
        }
        let Some(offset) = current["offset"].as_u64() else {
            return false;
        };
        offset
    };
    if v["nextCursor"].is_null() {
        return true;
    }
    let Some(text) = v["text"].as_str() else {
        return false;
    };
    // A continuation must make progress, otherwise a valid-looking cursor can
    // cause callers to request the same empty page indefinitely.
    if text.is_empty() {
        return false;
    }
    let Some(end) = offset.checked_add(text.encode_utf16().count() as u64) else {
        return false;
    };
    claims(&v["nextCursor"]).is_some_and(|next| {
        next["generation"] == generation
            && next["type"] == "text"
            && next["bodyRef"] == p["bodyRef"]
            && next["offset"].as_u64() == Some(end)
    })
}
fn context_attachments(v: &Value, p: &Value) -> bool {
    let (Some(actual), Some(selected)) = (v["attachments"].as_array(), p["files"].as_array())
    else {
        return false;
    };
    actual.len() == selected.len()
        && actual
            .iter()
            .zip(selected)
            .all(|(actual, selected)| eq(actual, selected, &["path", "hash"]))
}
fn section(v: &Value, p: &Value, generation: &str) -> bool {
    if !eq(v, p, &["target", "section"])
        || (!p["cursor"].is_null()
            && !cursor_matches(
                &p["cursor"],
                generation,
                &p["target"],
                &p["section"],
                &v["revision"],
                None,
            ))
    {
        return false;
    }
    rows(&v["items"], |row| {
        if row["kind"] == "contentRef" {
            return true;
        }
        match p["section"].as_str() {
            Some("summary") => {
                alias(row, "id", p, "/target/taskId")
                    && alias(row, "projectId", p, "/target/projectId")
            }
            Some("runtime") => {
                row["simulation"] == true
                    && row["liveVerified"] == false
                    && row.get("runOptions").is_some()
                    && row.get("children").is_some()
            }
            Some("queue") => row.get("items").is_some() && row.get("events").is_none(),
            Some("activity") => row.get("items").is_some() && row.get("events").is_some(),
            Some("review") => row.get("changes").is_some() && row.get("revision").is_some(),
            Some("session") => {
                row.get("nativeSession").is_some() && row.get("executionReceipts").is_some()
            }
            _ => false,
        }
    })
}
pub(super) fn matches(
    request: &CodeRequest,
    response: &CodeResponse,
    minimum_revision: Revision,
) -> bool {
    let Some(result) = &response.result else {
        return true;
    };
    let (Ok(operation), Ok(result)) = (
        serde_json::to_value(&request.operation),
        serde_json::to_value(result),
    ) else {
        return false;
    };
    let p = &operation["params"];
    let method = request.operation.method();
    let v = if method.is_mutation() {
        if result["stateRevision"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .is_none_or(|r| r < minimum_revision.0)
        {
            return false;
        }
        if result["outcome"] != "applied" {
            return true;
        }
        &result["value"]
    } else {
        &result
    };
    use CodeMethod::*;
    match method {
        Hello => {
            v["protocol"] == 2
                && v["generation"] == request.generation
                && v["capabilities"]["fixture"] == true
                && v["capabilities"]["realProviders"] == false
        }
        StateAck => alias(v, "acknowledgedRevision", p, "/revision"),
        Shutdown => v["persistenceDrained"] == true,
        CodeSnapshot => {
            v["capabilities"]["fixture"] == true && v["capabilities"]["realProviders"] == false
        }
        CodeTaskRead => section(v, p, &request.generation),
        CodeTasksPage => rows(&v["items"], |row| {
            row["kind"] == "contentRef"
                || (optional_eq(row, p, "projectId")
                    && (p["includeArchived"] == true || row["archived"] != true))
        }),
        CodeReviewDiff => {
            eq(v, p, &["path", "beforeHash", "afterHash"])
                && (v["revision"].is_null() || eq(v, p, &["revision"]))
        }
        CodeReviewFile => task(v, p) && eq(v, p, &["scope"]) && optional_eq(v, p, "runId"),
        CodeReviewFilePage => source_file(v, p),
        CodeReviewRun => task(v, p) && eq(v, p, &["runId"]),
        CodeReviewFeedback => ["taskId", "runId", "revision", "path"].iter().all(|key| {
            v.get(*key)
                .is_none_or(|value| value.is_null() || Some(value) == p.get(*key))
        }),
        CodeSourceNavigate => eq(v, p, &["operation", "path", "line", "column"]),
        CodeActionsRead => eq(v, p, &["projectId", "taskId"]),
        CodeImageRead => image_chunk(v, p, &request.generation),
        MessageTextRead => {
            if p["bodyRef"]
                .as_str()
                .is_some_and(|s| s.starts_with("code-content:"))
            {
                content_chunk(v, p, &request.generation)
            } else {
                legacy_text_chunk(v, p, &request.generation)
            }
        }
        CodeOutputRead => {
            v["selected"].is_null()
                || p.get("id").is_none()
                || alias(&v["selected"], "id", p, "/id")
        }
        CodeMcpRead => eq(v, p, &["sessionId"]),
        CodeDiscoveryInspect => alias(v, "ownerId", p, "/taskId"),
        CodeReviewCheckpoint => rows(&v["files"], |file| {
            alias(file, "checkpointId", p, "/id") && eq(file, v, &["revision"])
        }),
        CodeContextInspect => context_attachments(v, p),
        CodeImportRead => rows(&v["messages"], |message| {
            (p["messageId"].is_null() || alias(message, "id", p, "/messageId"))
                && message["offset"].as_u64() == Some(p["offset"].as_u64().unwrap_or(0))
        }),
        HistoryRead => history_page(v, p, &request.generation),
        // These remaining result DTOs have no requested owner/record identity
        // echo: project/activity pages are global; worktree and history-search
        // rows have no requested row ID; chat/import search IDs are discoveries;
        // prompt-shelf revision is newly observed, not a request precondition.
        // Their signed cursors still remain host-validated.
        CodeProjectsPage | CodeWorktreesRead | CodeHistoryFind | CodeChatsSearch
        | CodePromptsRead | CodeImportSearch | CodeActivityRead => true,
        CodeProjectSelect => alias(v, "projectId", p, "/id"),
        CodeProjectCreate | CodeProjectOpen => identifier(v, "projectId"),
        CodeTaskSelect => alias(v, "taskId", p, "/id") && identifier(v, "projectId"),
        CodeTaskCreate => {
            project(v, p) && identifier(v, "taskId") && v["taskId"] != p["target"]["taskId"]
        }
        CodeTaskRename => {
            alias(
                v,
                "taskId",
                p,
                if p.get("id").is_some() {
                    "/id"
                } else {
                    "/target/taskId"
                },
            ) && eq(v, p, &["title"])
        }
        CodeTaskFlags => {
            alias(v, "taskId", p, "/id")
                && optional_eq(v, p, "archived")
                && (p["archived"] == true && v["pinned"] == false || optional_eq(v, p, "pinned"))
        }
        CodeTaskDelete => alias(v, "taskId", p, "/id") && v["deleted"] == true,
        CodeSidebarMove => {
            eq(v, p, &["id", "kind", "section"])
                && (p["section"] != "project" || eq(v, p, &["projectId"]))
        }
        CodeInstructionsSet => project(v, p) && text_trim(v, p, "text"),
        CodeMemoriesSet => text_trim(v, p, "text"),
        CodeLessonPropose => {
            project(v, p) && identifier(v, "lessonId") && v["status"] == "proposed"
        }
        CodeLessonDecide => {
            project(v, p)
                && alias(v, "lessonId", p, "/id")
                && v["status"]
                    == match p["decision"].as_str() {
                        Some("accept") => "accepted",
                        Some("reject") => "rejected",
                        Some("revoke") => "revoked",
                        _ => return false,
                    }
        }
        CodeWorktreeCreate => {
            identifier(v, "projectId") && eq(v, p, &["branch"]) && identifier(v, "worktreeId")
        }
        CodeWorktreeRecover => {
            identifier(v, "projectId") && eq(v, p, &["branch"]) && identifier(v, "worktreeId")
        }
        CodeWorktreeArchive | CodeWorktreeRestore => {
            project(v, p) && alias(v, "worktreeId", p, "/id")
        }
        CodeWorktreeOpen => alias(v, "worktreeId", p, "/id") && identifier(v, "projectId"),
        CodeContextRecentPrepare => {
            task(v, p)
                && alias(&v["prepared"], "projectId", p, "/projectId")
                && alias(&v["prepared"], "taskId", p, "/taskId")
                && alias(&v["prepared"], "count", p, "/count")
        }
        CodeContextRecentStage => task(v, p) && eq(v, p, &["digest"]),
        CodeContextRecentRemove => task(v, p) && v["stagedDigest"].is_null(),
        CodeContextRecentPreference | CodeQueueEnabled => task(v, p) && eq(v, p, &["enabled"]),
        CodeDraftSave => eq(v, p, &["owner"]) && draft_matches(&v["draft"], p),
        CodeDraftTransfer => {
            v.get("draftRevision").is_some() && draft_matches(&v["draft"], &p["expected"])
        }
        CodePromptsPark => {
            v.get("draftRevision").is_some()
                && v["draft"].is_null()
                && (v["entries"]["kind"] == "contentRef"
                    || v["entries"].as_array().is_some_and(|rows| {
                        rows.iter()
                            .any(|entry| draft_matches(&entry["draft"], &p["expected"]))
                    }))
        }
        CodePromptsRemove => {
            v.get("draftRevision").is_some() && rows(&v["entries"], |entry| entry["id"] != p["id"])
        }
        // Restore may replace the selected shelf row with the prior draft. The
        // returned draft's former content is not echoed by this request.
        CodePromptsRestore => v.get("draftRevision").is_some(),
        CodeImageImport => {
            identifier(v, "id") && v["bytes"].as_u64().is_some_and(|n| n <= 8 * 1024 * 1024)
        }
        CodeImportPrepare => identifier(v, "token") && v.get("sourceDigest").is_some(),
        CodeImportConfirm => {
            alias(&v["preview"], "token", p, "/token")
                && rows(&v["ids"], |id| {
                    id.as_str()
                        .is_some_and(musebench_core::protocol::valid_identifier)
                })
        }
        CodeImportDiscard => eq(v, p, &["token"]) && v["discarded"] == true,
        CodeImportRemove => eq(v, p, &["id"]) && v["removed"] == true,
        CodePlanUpdate => {
            task(v, p)
                && text(&v["plan"], &p["plan"])
                && eq(v, p, &["criteria"])
                && v["approved"] == false
        }
        CodePlanApprove => task(v, p) && v["approved"] == true,
        CodeReviewMark => eq(v, p, &["taskId", "runId", "revision", "path", "reviewed"]),
        CodeReviewAccept => task(v, p) && eq(v, p, &["revision"]) && identifier(v, "checkpointId"),
        CodeCheckpointRestore => {
            task(v, p) && alias(v, "checkpointId", p, "/id") && eq(v, p, &["paths"])
        }
        CodeActionsSave => alias(v, "actionId", p, "/definition/id"),
        CodeActionsRun => {
            task(v, p)
                && eq(v, p, &["actionId"])
                && alias(v, "definitionRevision", p, "/revision")
                && identifier(v, "checkId")
        }
        CodeValidationSave => project(v, p) && eq(v, p, &["scripts"]),
        CodeWorktreeSetup => {
            (p["target"]["taskId"].is_null() && identifier(v, "taskId") || task(v, p))
                && identifier(v, "checkId")
        }
        CodeValidationRun | CodeCheckRun => task(v, p) && identifier(v, "checkId"),
        CodeCheckCancel => task(v, p) && identifier(v, "checkId") && v["status"] == "cancelled",
        CodePreviewStart => {
            task(v, p)
                && eq(v, p, &["script"])
                && ["starting", "running"].contains(&v["status"].as_str().unwrap_or(""))
        }
        CodePreviewStop => task(v, p) && v["stopped"] == true,
        CodePreviewInspect => task(v, p) && eq(v, p, &["revision"]) && v["inspected"] == true,
        CodeRuntimeConnect => task(v, p) && eq(v, p, &["transport", "fullAccess"]),
        CodeRuntimeDisconnect => {
            task(v, p) && v["disconnected"] == true && v["cleanup"] == "confirmed"
        }
        CodeRuntimeAccess => task(v, p) && eq(v, p, &["fullAccess"]),
        CodeRuntimeOptions => {
            task(v, p)
                && p["runOptions"].as_object().is_some_and(|fields| {
                    fields
                        .iter()
                        .all(|(key, value)| v["runOptions"].get(key) == Some(value))
                })
        }
        CodeRuntimeModels => v.get("catalog").is_some(),
        CodeMessageSend => {
            task(v, p)
                && ((v["acceptance"] == "accepted" && identifier(v, "receiptId"))
                    || (v["acceptance"] == "local-journal" && identifier(v, "messageId")))
        }
        // These methods have no source-backed applied admission. They may only return
        // rejected/unknown, handled above. Never accept an invented applied receipt.
        CodeRuntimeApproval | CodeChildResume => false,
        CodeRuntimeInput => {
            task(v, p)
                && eq(v, p, &["sessionId", "userInputId", "turnId", "operation"])
                && p["operation"] != "engage"
                && accepted(v)
        }
        CodeQueueAdd => task(v, p) && identifier(v, "queuedId"),
        CodeQueueMove => task(v, p) && alias(v, "queuedId", p, "/id") && eq(v, p, &["beforeId"]),
        CodeQueueBeginEdit => task(v, p) && alias(v, "queuedId", p, "/id") && v["paused"] == true,
        CodeQueueEdit => {
            task(v, p)
                && alias(v, "queuedId", p, "/id")
                && matches!((v["revision"].as_u64(),p["expectedRevision"].as_u64()),(Some(a),Some(b)) if a>b)
        }
        CodeQueueSend => {
            task(v, p)
                && alias(v, "queuedId", p, "/id")
                && v["acceptance"] == "accepted"
                && identifier(v, "receiptId")
        }
        CodeQueueSteer => {
            task(v, p)
                && alias(v, "queuedId", p, "/id")
                && alias(v, "turnId", p, "/expectedTurnId")
                && accepted(v)
        }
        CodeQueueRemove => task(v, p) && alias(v, "queuedId", p, "/id") && v["removed"] == true,
        CodeQueuePause => task(v, p) && v["paused"] == true,
        CodeQueueResume => {
            task(v, p)
                && v["acceptance"] == "accepted"
                && identifier(v, "receiptId")
                && identifier(v, "queuedId")
        }
        CodeMessageSteer => task(v, p) && alias(v, "turnId", p, "/expectedTurnId") && accepted(v),
        CodeChatFork | CodeChatSide | CodeQueueSide => {
            project(v, p)
                && alias(
                    v,
                    "sourceTaskId",
                    p,
                    if p.get("taskId").is_some() {
                        "/taskId"
                    } else {
                        "/target/taskId"
                    },
                )
                && identifier(v, "taskId")
                && v["taskId"] != v["sourceTaskId"]
        }
        CodeWorkflowSave => alias(v, "workflowId", p, "/workflow/id"),
        CodeWorkflowDelete => alias(v, "workflowId", p, "/id") && v["deleted"] == true,
        CodeWorkflowQueue => {
            task(v, p) && eq(v, p, &["workflowId"]) && alias(v, "requestId", p, "/id")
        }
        CodeContextHandoff => {
            eq(v, p, &["sourceTaskId", "targetTaskId"])
                && alias(v, "requestId", p, "/id")
                && identifier(v, "queuedId")
        }
        CodeGoalSet => task(v, p) && text_trim(v, p, "objective") && eq(v, p, &["status"]),
        CodeGoalContinue => {
            task(v, p)
                && eq(v, p, &["maxRounds"])
                && v["armed"] == true
                && identifier(v, "driverId")
        }
        CodeGoalPause => task(v, p) && v["armed"] == false,
        CodeReviewerCreate => {
            eq(v, p, &["parentTaskId"])
                && identifier(v, "taskId")
                && v["taskId"] != p["parentTaskId"]
                && identifier(v, "receiptId")
                && v["acceptance"] == "accepted"
        }
        CodeReviewerIntegrate => {
            alias(v, "reviewerTaskId", p, "/taskId") && identifier(v, "taskId")
        }
        CodeReviewerCancel => task(v, p) && v["stopped"] == true,
        CodeChildInspect => {
            eq(v, p, &["sessionId", "itemId", "revision"])
                && v["status"] == "ready"
                && v["childSessionId"] == v["data"]["session"]["sessionId"]
        }
        CodeChildSend => child(v, p, "sendMessage"),
        CodeChildFollowup => child(v, p, "followupTask"),
        CodeChildInterrupt => child(v, p, "interrupt"),
        CodeChildStop => child(v, p, "stop"),
        CodeChildReopen => child(v, p, "reopen"),
        CodeChildClose => child(v, p, "close"),
        CodeChildReadResult => child(v, p, "readResult"),
        CodeChildRetry => child(v, p, "retry") && eq(v, p, &["childId", "attempt"]),
        CodeChildSkip => child(v, p, "skip") && eq(v, p, &["childId", "attempt"]),
        CodeSessionCompact => {
            task(v, p)
                && eq(v, p, &["sessionId", "turnId"])
                && identifier(v, "commandId")
                && ["accepted", "noop"].contains(&v["admission"].as_str().unwrap_or(""))
        }
        CodeSessionRecover => {
            task(v, p)
                && eq(v, p, &["choice"])
                && (p["choice"] != "fresh" || v["sessionId"].is_null())
        }
        CodeWorkStop => task(v, p) && eq(v, p, &["id", "controlId"]) && v["stopped"] == true,
        CodeActivityMark => eq(v, p, &["ids", "read"]),
        CodeRefresh => {
            if p["target"]["taskId"].is_null() {
                project(v, p)
            } else {
                task(v, p)
            }
        }
        CodeErrorClear => literal(v, "cleared", json!(true)),
    }
}

#[cfg(test)]
mod task2b_deferred_draft_tests {
    use super::*;
    use crate::code_client::CodeSession;
    use musebench_core::code_protocol::{CodeData, CodeDraft, CodeResult};

    fn fixture(point_count: usize) -> (CodeRequest, Value, Value) {
        // Same valid imported image, exact 500-point pen, comment, and rich
        // draft shape as the retained native source fixture. This isolated
        // DTO fixture does not import a file, authenticate a token, or hydrate.
        let image_id = "a38a4ff7320a3d8764ac959b264f15e335360d7c1e23a0627dee7f366c95c58f";
        let points: Vec<_> = (0..point_count)
            .map(|index| {
                if index % 2 == 0 {
                    json!({"x":0.1234567890123456,"y":0.8765432109876543})
                } else {
                    json!({"x":0.2345678901234567,"y":0.7654321098765432})
                }
            })
            .collect();
        let params = json!({
            "owner":{"projectId":"fixture-project","taskId":"fixture-task"},
            "expectedDraftRevision":"1","text":"Measurement Code 0 café 漢字","mode":"plan",
            "files":[{"path":"fixture/café.rs","hash":"a".repeat(64)}],
            "images":[{"id":image_id,"name":"platform.png","mime":"image/png","bytes":68,
                "annotation":{"source":{"id":image_id,"name":"platform.png","mime":"image/png","bytes":68},
                    "marks":[{"kind":"pen","color":"#3b82f6","points":points},
                        {"kind":"comment","x":0.25,"y":0.5,"text":"Actual image café 漢字 🧭"}]}}],
            "annotations":[{"id":"autosave-note","page":"https://fixture.example/path",
                "target":{"selector":"html > body > article","tag":"article","title":"café 漢字",
                    "text":"bounded source evidence","rect":{"x":0.1,"y":0.2,"width":0.3,"height":0.4},
                    "styles":{"color":"red","fontSize":"14px"}},
                "note":"Full payload café 漢字","styleChanges":{"opacity":"0.75","borderRadius":"2px"}}]
        });
        let request: CodeRequest = serde_json::from_value(json!({"protocol":2,"generation":"fixture",
            "kind":"request","requestId":"deferred-draft","method":"code.draft.save","params":params})).unwrap();
        request.validate().unwrap();
        let draft: CodeDraft =
            serde_json::from_value(json!({"text":params["text"],"mode":params["mode"],
            "files":params["files"],"images":params["images"],"annotations":params["annotations"]}))
            .unwrap();
        let inline = json!({"protocol":2,"generation":"fixture","kind":"response",
            "requestId":"deferred-draft","method":"code.draft.save",
            "result":{"operationId":"deferred-draft","method":"code.draft.save","target":params["owner"],
                "outcome":"applied","stateRevision":"2","value":{"owner":params["owner"],"draft":draft}}});
        let mut deferred = inline.clone();
        let encoded =
            serde_json::to_string(&params["images"][0]["annotation"]["marks"][0]["points"])
                .unwrap();
        if point_count == 500 {
            assert_eq!(
                encoded.len(),
                24001,
                "match actual source retained point-list metadata"
            );
        }
        *deferred
            .pointer_mut("/result/value/draft/images/0/annotation/marks/0/points")
            .unwrap() = json!({
            "kind":"contentRef","bodyRef":"code-content:isolated-test-token",
            "encoding":"json","bytes":encoded.len(),"characters":encoded.encode_utf16().count(),
            "hash":"b".repeat(64),"records":point_count
        });
        (request, inline, deferred)
    }

    #[test]
    fn task2b_binding_admits_valid_deferred_points_for_later_exact_hydration() {
        // A 500-point inline wire response is correctly forbidden by the
        // <=100 response-array budget; source projects it before transport.
        // Keep the inline control valid with its own matching two-point request.
        let (control_request, inline, _) = fixture(2);
        let inline: CodeResponse = serde_json::from_value(inline).unwrap();
        assert!(
            matches(&control_request, &inline, Revision(0)),
            "bounded inline fixture must bind before testing projection"
        );
        let (request, _, deferred) = fixture(500);
        let response: CodeResponse = serde_json::from_value(deferred).unwrap();
        assert!(matches(&request, &response, Revision(0)),
            "valid source-deferred image points must pass the actual binding boundary for later full hydration");
        let mut session = CodeSession::new(request.generation.clone()).unwrap();
        let id = request.request_id.clone();
        session.enqueue(request).unwrap();
        session.mark_dispatched(&id).unwrap();
        session
            .accept(response)
            .expect("same valid projected DTO must traverse real CodeSession::accept");
        assert!(!session.is_disconnected());
        let response = session.take_response(&id).unwrap().unwrap();
        let Some(CodeResult::CodeDraftSave(receipt)) = response.result else {
            panic!("typed draft receipt required");
        };
        let Some(CodeData::Inline(value)) = receipt.value else {
            panic!("outer mutation value is inline");
        };
        let CodeData::Inline(images) = value.draft.unwrap().images else {
            panic!("image list is inline");
        };
        let CodeData::Inline(marks) = &images[0].annotation.as_ref().unwrap().marks else {
            panic!("marks list is inline");
        };
        assert!(matches!(&marks[0].points, Some(CodeData::Reference(_))),
            "provisional transport admission must retain opaque points, never fabricate full payload evidence");
    }

    #[test]
    fn task2b_binding_keeps_deferred_siblings_and_declared_point_shape_bound() {
        let (request, _, deferred) = fixture(500);
        for (path, replacement) in [
            ("/result/value/owner/taskId", json!("foreign-task")),
            ("/result/value/draft/text", json!("different text")),
            ("/result/value/draft/mode", json!("chat")),
            ("/result/value/draft/files/0/hash", json!("c".repeat(64))),
            ("/result/value/draft/images/0/id", json!("c".repeat(64))),
            ("/result/value/draft/images/0/name", json!("different.png")),
            ("/result/value/draft/images/0/mime", json!("image/jpeg")),
            ("/result/value/draft/images/0/bytes", json!(69)),
            (
                "/result/value/draft/images/0/annotation/source/id",
                json!("c".repeat(64)),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/0/color",
                json!("#ef4444"),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/1/text",
                json!("changed comment"),
            ),
            (
                "/result/value/draft/annotations/0/note",
                json!("changed browser note"),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/0/points/encoding",
                json!("utf8"),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/0/points/bytes",
                json!(24000),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/0/points/characters",
                json!(24000),
            ),
            (
                "/result/value/draft/images/0/annotation/marks/0/points/records",
                json!(499),
            ),
        ] {
            let mut forged = deferred.clone();
            *forged.pointer_mut(path).unwrap() = replacement;
            let response: CodeResponse = serde_json::from_value(forged).unwrap();
            assert!(
                !matches(&request, &response, Revision(0)),
                "mismatched draft binding accepted at {path}"
            );
        }
    }

    #[test]
    fn task2b_binding_js_utf8_text_keeps_unicode_byte_and_utf16_lengths_distinct() {
        let (request, _, mut projected) = fixture(500);
        let mut request_json = serde_json::to_value(request).unwrap();
        let text = "漢🧭".repeat(3000); // Valid ordinary draft, over the real 16KiB source threshold.
        assert_eq!(text.len(), 21000);
        assert_eq!(text.encode_utf16().count(), 9000);
        assert_eq!(text.chars().count(), 6000);
        request_json["params"]["text"] = json!(text);
        let request: CodeRequest = serde_json::from_value(request_json).unwrap();
        request.validate().unwrap();
        projected["result"]["value"]["draft"]["text"] = json!({"kind":"contentRef",
            "bodyRef":"code-content:isolated-unicode-token","encoding":"utf8",
            "bytes":21000,"characters":9000,"hash":"c".repeat(64)});
        let response: CodeResponse = serde_json::from_value(projected.clone()).unwrap();
        assert!(matches(&request, &response, Revision(0)));
        for (key, wrong) in [("bytes", 9000), ("characters", 6000)] {
            let mut wrong_shape = projected.clone();
            wrong_shape["result"]["value"]["draft"]["text"][key] = json!(wrong);
            let response: CodeResponse = serde_json::from_value(wrong_shape).unwrap();
            assert!(
                !matches(&request, &response, Revision(0)),
                "UTF8 bytes and UTF16 characters cannot be conflated at {key}"
            );
        }
    }

    #[test]
    fn task2b_binding_js_points_use_integral_and_exponent_rendering_lengths() {
        for (x, y, js_point) in [
            (1e-7, 0.0, r#"{"x":1e-7,"y":0}"#),
            (1e-6, 1.0, r#"{"x":0.000001,"y":1}"#),
        ] {
            let (request, _, mut projected) = fixture(500);
            let mut request_json = serde_json::to_value(request).unwrap();
            let points: Vec<_> = (0..500).map(|_| json!({"x":x,"y":y})).collect();
            let points = json!(points);
            let serde_bytes = serde_json::to_vec(&points).unwrap().len();
            let source_json = format!("[{}]", vec![js_point; 500].join(","));
            assert_ne!(
                source_json.len(),
                serde_bytes,
                "vector must distinguish ECMAScript and serde f64 rendering"
            );
            request_json["params"]["images"][0]["annotation"]["marks"][0]["points"] = points;
            let request: CodeRequest = serde_json::from_value(request_json).unwrap();
            request.validate().unwrap();
            let reference = &mut projected["result"]["value"]["draft"]["images"][0]["annotation"]
                ["marks"][0]["points"];
            reference["bytes"] = json!(source_json.len());
            reference["characters"] = json!(source_json.encode_utf16().count());
            let response: CodeResponse = serde_json::from_value(projected.clone()).unwrap();
            assert!(
                matches(&request, &response, Revision(0)),
                "valid source coordinate JSON lengths rejected for {js_point}"
            );
            projected["result"]["value"]["draft"]["images"][0]["annotation"]["marks"][0]
                ["points"]["bytes"] = json!(serde_bytes);
            let response: CodeResponse = serde_json::from_value(projected).unwrap();
            assert!(
                !matches(&request, &response, Revision(0)),
                "a serde-rendered byte count is not the source JSON byte count"
            );
        }
    }

    #[test]
    fn task2b_binding_js_json_list_counts_unicode_and_escapes_as_declared() {
        // Pure list-shape helper coverage, not a native Code payload fixture or
        // a claim that this two-row list would be deferred by the source.
        let expected = json!(["漢🧭", "\n\"\\"]);
        let source_json = r#"["漢🧭","\n\"\\"]"#;
        assert_ne!(source_json.len(), source_json.encode_utf16().count());
        let mut reference = json!({"kind":"contentRef","encoding":"json","records":2,
            "bytes":source_json.len(),"characters":source_json.encode_utf16().count()});
        assert!(draft_projected_value(&reference, &expected));
        reference["characters"] = json!(source_json.chars().count());
        assert!(
            !draft_projected_value(&reference, &expected),
            "astral scalar count cannot substitute UTF16 JSON characters"
        );
        reference["characters"] = json!(source_json.encode_utf16().count());
        reference["bytes"] = json!(source_json.encode_utf16().count());
        assert!(
            !draft_projected_value(&reference, &expected),
            "JSON UTF16 count cannot substitute UTF8 bytes"
        );
    }
    #[test]
    fn legacy_text_continuation_must_advance() {
        let body = "eyJnZW5lcmF0aW9uIjoiZyIsInR5cGUiOiJib2R5IiwicmVjb3JkUmV2aXNpb24iOiJyIn0.sig";
        let request = json!({"bodyRef": body, "cursor": null});
        let mut page = json!({"recordRevision":"r", "text":"", "nextCursor":"eyJnZW5lcmF0aW9uIjoiZyIsInR5cGUiOiJ0ZXh0IiwiYm9keVJlZiI6ImV5Sm5aVzVsY21GMGFXOXVJam9pWnlJc0luUjVjR1VpT2lKaWIyUjVJaXdpY21WamIzSmtVbVYyYVhOcGIyNGlPaUp5SW4wLnNpZyIsIm9mZnNldCI6MH0.sig"});
        assert!(!legacy_text_chunk(&page, &request, "g"));
        page["nextCursor"] = Value::Null;
        assert!(legacy_text_chunk(&page, &request, "g"));
        page["text"] = json!("🧭");
        page["nextCursor"] = json!("eyJnZW5lcmF0aW9uIjoiZyIsInR5cGUiOiJ0ZXh0IiwiYm9keVJlZiI6ImV5Sm5aVzVsY21GMGFXOXVJam9pWnlJc0luUjVjR1VpT2lKaWIyUjVJaXdpY21WamIzSmtVbVYyYVhOcGIyNGlPaUp5SW4wLnNpZyIsIm9mZnNldCI6Mn0.sig");
        assert!(legacy_text_chunk(&page, &request, "g"));
    }

}
