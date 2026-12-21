//! Human-readable, source-bound questions and one-time approval choices.
use crate::msp_handshake::Error;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRequest {
    pub session_id: String,
    pub turn_id: String,
    pub request_id: String,
    pub revision: u64,
    pub body: PendingRequestBody,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingRequestBody {
    Approval(ApprovalPrompt),
    Input(Vec<InputQuestion>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalPrompt {
    pub source_index: u64,
    pub tool: String,
    pub subject: String,
    pub args: String,
    pub approval_allowed: bool,
    pub choices: Vec<ApprovalChoice>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalChoice {
    pub choice_id: String,
    pub decision: String,
    pub label: String,
    pub rule_preview: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<InputOption>,
    pub multiple: bool,
    pub min_selections: usize,
    pub max_selections: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum InputAnswer {
    Single {
        #[serde(rename = "questionId")]
        question_id: String,
        #[serde(rename = "selectedLabel")]
        label: String,
    },
    Multiple {
        #[serde(rename = "questionId")]
        question_id: String,
        #[serde(rename = "selectedLabels")]
        labels: Vec<String>,
    },
    Text {
        #[serde(rename = "questionId")]
        question_id: String,
        #[serde(rename = "freeText")]
        text: String,
    },
}
impl InputAnswer {
    fn question_id(&self) -> &str {
        match self {
            Self::Single { question_id, .. }
            | Self::Multiple { question_id, .. }
            | Self::Text { question_id, .. } => question_id,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingResponseAction {
    Choice { choice_id: String },
    DenyAndClose,
    Answer { answers: Vec<InputAnswer> },
    CancelInput,
}

pub(super) fn text(value: &Value, max: usize) -> Result<&str, Error> {
    value
        .as_str()
        .filter(|s| {
            !crate::msp_handshake::source_trim(s).is_empty() && s.encode_utf16().count() <= max
        })
        .ok_or(Error::Protocol)
}
pub(super) fn id(value: &Value, max: usize) -> Result<&str, Error> {
    text(value, max).and_then(|s| {
        if s.chars().any(char::is_control) {
            Err(Error::Protocol)
        } else {
            Ok(s)
        }
    })
}
fn describe(v: &Value) -> Result<(String, bool), Error> {
    if v.is_null() {
        return Ok((String::new(), false));
    }
    let s = if let Some(s) = v.as_str() {
        s.to_owned()
    } else {
        serde_json::to_string_pretty(v).map_err(|_| Error::Protocol)?
    };
    let mut len = 0;
    let mut end = 0;
    for c in s.chars() {
        len += c.len_utf16();
        if len > 65536 {
            return Ok((s[..end].to_owned(), false));
        }
        end += c.len_utf8();
    }
    Ok((s, !v.is_null()))
}
pub(super) fn approval(p: &Value) -> Result<ApprovalPrompt, Error> {
    let requirement = &p["currentRequirementId"];
    if requirement["approvalId"] != p["approvalId"] {
        return Err(Error::Protocol);
    }
    let source_index = requirement["sourceIndex"]
        .as_u64()
        .filter(|n| *n <= 9_007_199_254_740_991)
        .ok_or(Error::Protocol)?;
    let mut ids = HashSet::new();
    let mut choices = Vec::new();
    let offered = p["availableChoices"].as_array().ok_or(Error::Protocol)?;
    if offered.len() > 64 {
        return Err(Error::Capacity);
    }
    for v in offered {
        if v["scope"] != "once"
            || !matches!(
                v["decision"].as_str(),
                Some("approved" | "denied" | "abort")
            )
        {
            continue;
        }
        let choice_id = id(&v["choiceId"], 200)?;
        if !ids.insert(choice_id) {
            return Err(Error::Protocol);
        }
        let label = if let Some(l) = v.get("label") {
            text(l, 4000)?.to_owned()
        } else {
            match v["decision"].as_str() {
                Some("approved") => "Allow once",
                Some("abort") => "Abort",
                _ => "Deny once",
            }
            .into()
        };
        let rule_preview = v
            .get("rulePreview")
            .map(|s| text(s, 4000).map(str::to_owned))
            .transpose()?;
        choices.push(ApprovalChoice {
            choice_id: choice_id.into(),
            decision: v["decision"].as_str().unwrap().into(),
            label,
            rule_preview,
        });
    }
    let (tool, complete_tool) = describe(&p["toolName"])?;
    let (subject, complete_subject) = describe(&p["subject"])?;
    let (args, complete_args) = describe(&p["rawArgs"])?;
    let approval_allowed = complete_tool
        && complete_subject
        && complete_args
        && !tool.trim().is_empty()
        && !subject.trim().is_empty();
    Ok(ApprovalPrompt {
        source_index,
        tool,
        subject,
        args,
        approval_allowed,
        choices,
    })
}
pub(super) fn questions(p: &Value) -> Result<Vec<InputQuestion>, Error> {
    let rows = p["questions"]
        .as_array()
        .filter(|v| (1..=3).contains(&v.len()))
        .ok_or(Error::Protocol)?;
    let mut ids = HashSet::new();
    let mut result = Vec::new();
    for q in rows {
        let qid = id(&q["id"], 64)?;
        if !ids.insert(qid) {
            return Err(Error::Protocol);
        }
        let options = q["options"]
            .as_array()
            .filter(|v| (2..=3).contains(&v.len()))
            .ok_or(Error::Protocol)?;
        let mut labels = HashSet::new();
        let options = options
            .iter()
            .map(|o| {
                let label = text(&o["label"], 80)?;
                if !labels.insert(label) {
                    return Err(Error::Protocol);
                }
                Ok(InputOption {
                    label: label.into(),
                    description: o
                        .get("description")
                        .map(|v| text(v, 240).map(str::to_owned))
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let selection = &q["selection"];
        let num = |k, default| -> Result<usize, Error> {
            match selection.get(k) {
                None | Some(Value::Null) => Ok(default),
                Some(v) => v
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(Error::Protocol),
            }
        };
        let (multiple, min_selections, max_selections) = match selection["mode"].as_str() {
            Some("single") => (false, 1, 1),
            Some("multiple") => (
                true,
                num("minSelections", 1)?,
                num("maxSelections", options.len())?,
            ),
            _ => return Err(Error::Protocol),
        };
        if min_selections < 1 || max_selections < min_selections || max_selections > options.len() {
            return Err(Error::Protocol);
        }
        result.push(InputQuestion {
            id: qid.into(),
            header: text(&q["header"], 12)?.into(),
            question: text(&q["question"], 4000)?.into(),
            options,
            multiple,
            min_selections,
            max_selections,
        });
    }
    Ok(result)
}
pub(super) fn validate_answers(
    questions: &[InputQuestion],
    answers: &[InputAnswer],
) -> Result<(), Error> {
    if questions.len() != answers.len() {
        return Err(Error::Protocol);
    }
    for q in questions {
        let a = answers
            .iter()
            .find(|a| a.question_id() == q.id)
            .ok_or(Error::Protocol)?;
        let offered = |label: &str| q.options.iter().any(|o| o.label == label);
        let ok = match a {
            InputAnswer::Single { label, .. } => !q.multiple && offered(label),
            InputAnswer::Multiple { labels, .. } => {
                q.multiple
                    && (q.min_selections..=q.max_selections).contains(&labels.len())
                    && labels.iter().collect::<HashSet<_>>().len() == labels.len()
                    && labels.iter().all(|s| offered(s))
            }
            InputAnswer::Text { text, .. } => {
                !crate::msp_handshake::source_trim(text).is_empty()
                    && text.encode_utf16().count() <= 500
            }
        };
        if !ok {
            return Err(Error::Protocol);
        }
    }
    Ok(())
}

impl PendingResponseAction {
    pub fn submitted_answers(&self) -> Option<Value> {
        if let Self::Answer { answers } = self {
            serde_json::to_value(answers).ok()
        } else {
            None
        }
    }
}
impl PendingRequest {
    pub fn allows(&self, action: &PendingResponseAction) -> bool {
        match (&self.body, action) {
            (PendingRequestBody::Approval(p), PendingResponseAction::Choice { choice_id }) => {
                p.choices.iter().any(|c| {
                    c.choice_id == *choice_id && (c.decision != "approved" || p.approval_allowed)
                })
            }
            (PendingRequestBody::Approval(p), PendingResponseAction::DenyAndClose) => p
                .choices
                .iter()
                .any(|c| c.decision == "denied" || c.decision == "abort"),
            (PendingRequestBody::Input(q), PendingResponseAction::Answer { answers }) => {
                validate_answers(q, answers).is_ok()
            }
            (PendingRequestBody::Input(_), PendingResponseAction::CancelInput) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod answer_wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_answer_stays_text_only() {
        // Both reviewed SDKs reserve attachments on userInput/answer.
        let answer = json!({"questionId": "q1", "freeText": "Reviewed text"});
        let action = PendingResponseAction::Answer {
            answers: vec![serde_json::from_value(answer.clone()).unwrap()],
        };
        assert_eq!(action.submitted_answers(), Some(json!([answer])));
        for key in ["attachments", "files", "filePath"] {
            let mut unsupported = answer.clone();
            unsupported[key] = json!(["untrusted"]);
            assert!(serde_json::from_value::<InputAnswer>(unsupported).is_err());
        }
    }
}
