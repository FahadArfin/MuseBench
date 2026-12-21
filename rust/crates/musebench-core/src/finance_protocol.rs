//! Native Finance wire contracts; calculations remain in `finance` and the retained service.
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const FINANCE_INLINE_BYTES: usize = 128 * 1024;
pub const FINANCE_METHODS: &[&str] = &[
    "finance.summary.read",
    "finance.transactions.read",
    "finance.command",
    "finance.question.submit",
];
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum FinanceRequest {
    #[serde(rename = "finance.summary.read")]
    Summary(SummaryRequest),
    #[serde(rename = "finance.transactions.read")]
    Transactions(TransactionsRequest),
    #[serde(rename = "finance.command")]
    Command(CommandRequest),
    #[serde(rename = "finance.question.submit")]
    Question(QuestionRequest),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SummaryRequest {
    pub month: String,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransactionsRequest {
    pub revision: u64,
    pub month: String,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QuestionMode {
    Local,
    Sample,
    Muse,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionRequest {
    pub revision: u64,
    pub month: String,
    pub currency: String,
    pub question: String,
    pub mode: QuestionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinanceConsent {
    pub id: String,
    pub generation: String,
    pub owner_id: String,
    pub summary_revision: u64,
    pub month: String,
    pub currency: String,
    pub question_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandRequest {
    pub revision: u64,
    pub command: FinanceCommand,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum FinanceCommand {
    State,
    Link {
        #[serde(rename = "itemId", default, skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    FinishLink,
    CancelLink {
        #[serde(
            rename = "acknowledgeUnknown",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        acknowledge_unknown: Option<bool>,
    },
    Sync {
        #[serde(rename = "itemId", default, skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    Unlink {
        #[serde(rename = "itemId")]
        item_id: String,
    },
    Budget {
        currency: String,
        category: String,
        #[serde(rename = "amountMinor")]
        amount_minor: i64,
    },
    ImportPreview {
        grant: String,
        options: CsvOptions,
    },
    ImportCommit {
        id: String,
    },
    ImportCancel {
        id: String,
    },
    Forget,
    ClearError,
    StopQuestion,
    ConfigureSecure {
        grant: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CsvOptions {
    pub currency: String,
    pub account_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positive: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<CsvColumns>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CsvColumns {
    pub date: String,
    pub description: String,
    pub amount: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,
}
fn identity(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 256 && !s.chars().any(|c| c < ' ')
}
fn scope(month: &str, currency: &str) -> bool {
    let b = month.as_bytes();
    b.len() == 7
        && b[4] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && month[5..]
            .parse::<u8>()
            .is_ok_and(|m| (1..=12).contains(&m))
        && currency.len() == 3
        && currency.bytes().all(|b| b.is_ascii_uppercase())
}
impl FinanceRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        let valid = match self {
            Self::Summary(p) => scope(&p.month, &p.currency),
            Self::Transactions(p) => {
                scope(&p.month, &p.currency)
                    && p.revision <= 9_007_199_254_740_991
                    && p.page_size.is_none_or(|n| (1..=100).contains(&n))
                    && p.query
                        .as_ref()
                        .is_none_or(|s| s.encode_utf16().count() <= 200)
                    && [&p.cursor, &p.account_id]
                        .iter()
                        .all(|s| s.as_ref().is_none_or(|s| identity(s)))
            }
            Self::Question(p) => {
                scope(&p.month, &p.currency)
                    && p.revision <= 9_007_199_254_740_991
                    && !p.question.trim().is_empty()
                    && p.question.encode_utf16().count() <= 2000
                    && !p
                        .question
                        .chars()
                        .any(|c| c < ' ' && !['\t', '\n', '\r'].contains(&c))
                    && p.consent_id.as_ref().is_none_or(|s| identity(s))
            }
            Self::Command(p) => {
                p.revision <= 9_007_199_254_740_991
                    && match &p.command {
                        FinanceCommand::Budget {
                            currency,
                            category,
                            amount_minor,
                        } => {
                            scope("2026-01", currency)
                                && !category.trim().is_empty()
                                && category.encode_utf16().count() <= 80
                                && (0..=1_000_000_000_000).contains(amount_minor)
                        }
                        FinanceCommand::Link { item_id } | FinanceCommand::Sync { item_id } => {
                            item_id.as_ref().is_none_or(|s| identity(s))
                        }
                        FinanceCommand::Unlink { item_id } => identity(item_id),
                        FinanceCommand::ImportCommit { id }
                        | FinanceCommand::ImportCancel { id } => identity(id),
                        FinanceCommand::ConfigureSecure { grant } => identity(grant),
                        FinanceCommand::ImportPreview { grant, options } => {
                            identity(grant)
                                && scope("2026-01", &options.currency)
                                && !options.account_name.trim().is_empty()
                                && options.account_name.encode_utf16().count() <= 80
                                && options
                                    .positive
                                    .as_ref()
                                    .is_none_or(|s| ["expense", "income"].contains(&s.as_str()))
                                && options.columns.as_ref().is_none_or(|c| {
                                    [
                                        Some(&c.date),
                                        Some(&c.description),
                                        Some(&c.amount),
                                        c.category.as_ref(),
                                        c.flow.as_ref(),
                                    ]
                                    .iter()
                                    .all(|s| s.is_none_or(|s| s.encode_utf16().count() <= 200))
                                })
                        }
                        _ => true,
                    }
            }
        };
        if valid {
            Ok(())
        } else {
            Err("Invalid Finance request")
        }
    }
    pub fn mutation(&self) -> bool {
        matches!(self, Self::Command(_) | Self::Question(_))
    }
}
/// Exact source-domain amount parsing for native budget input. Never parse money as f64.
pub fn parse_budget(
    text: &str,
    currency: &str,
    runtime: &dyn crate::finance::CurrencyRuntime,
) -> Result<i64, crate::finance::FinanceError> {
    crate::finance::money::money_minor(&Value::String(text.into()), currency, runtime)
}
