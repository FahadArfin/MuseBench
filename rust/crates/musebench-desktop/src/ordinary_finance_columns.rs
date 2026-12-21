//! Closed optional column names for the original Finance CSV parser.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinanceColumns {
    pub date: String,
    pub description: String,
    pub amount: String,
    pub category: String,
    pub r#type: String,
}
impl Default for FinanceColumns {
    fn default() -> Self {
        Self {
            date: "Date".into(),
            description: "Description".into(),
            amount: "Amount".into(),
            category: "Category".into(),
            r#type: "Type".into(),
        }
    }
}
impl FinanceColumns {
    pub fn valid(&self) -> bool {
        [
            &self.date,
            &self.description,
            &self.amount,
            &self.category,
            &self.r#type,
        ]
        .iter()
        .enumerate()
        .all(|(i, v)| {
            v.encode_utf16().count() <= 200
                && !v.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
                && (i >= 3 || !v.trim().is_empty())
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_optional_fields_and_utf16_bounds() {
        let mut v = FinanceColumns::default();
        assert!(v.valid());
        assert_eq!(serde_json::to_value(&v).unwrap()["type"], "Type");
        v.category.clear();
        v.r#type.clear();
        assert!(v.valid());
        v.date.clear();
        assert!(!v.valid());
        v.date = "When".into();
        v.description = "\u{1f9ed}".repeat(100);
        assert!(v.valid());
        v.description.push('x');
        assert!(!v.valid());
    }
}
