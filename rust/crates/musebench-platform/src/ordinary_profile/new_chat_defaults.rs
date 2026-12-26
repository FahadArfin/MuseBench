#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewChatDefaults {
    pub reasoning: String,
    pub approval: String,
}

impl Default for NewChatDefaults {
    fn default() -> Self {
        Self {
            reasoning: "high".into(),
            approval: "ask".into(),
        }
    }
}

impl NewChatDefaults {
    pub const REASONING: [&'static str; 8] = [
        "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
    ];
    pub const APPROVAL: [&'static str; 3] = ["ask", "auto", "never"];

    fn from_preferences(prefs: &Map<String, Value>) -> Self {
        let mut defaults = Self::default();
        if let Some(value) = prefs
            .get("defaultReasoning")
            .and_then(Value::as_str)
            .filter(|v| Self::REASONING.contains(v))
        {
            defaults.reasoning = value.into();
        }
        if let Some(value) = prefs
            .get("defaultApproval")
            .and_then(Value::as_str)
            .filter(|v| Self::APPROVAL.contains(v))
        {
            defaults.approval = value.into();
        }
        defaults
    }

    fn valid(&self) -> bool {
        Self::REASONING.contains(&self.reasoning.as_str())
            && Self::APPROVAL.contains(&self.approval.as_str())
    }

    pub(crate) fn options(&self) -> Option<Value> {
        // A fresh CLI home can report an empty model catalog. Leave the model
        // unset so Muse uses its account default. Explicit per-chat choices
        // still go through the model catalog and effort checks before dispatch.
        self.valid().then(|| serde_json::json!({
            "reasoning": self.reasoning,
            "approval": self.approval,
        }))
    }
}

#[cfg(test)]
#[test]
fn new_chat_defaults_use_the_provider_model_and_preserve_user_preferences() {
    let mut defaults = NewChatDefaults::default();
    let options = defaults.options().unwrap();
    assert!(options.get("model").is_none());
    assert_eq!(options["reasoning"], "high");
    assert_eq!(options["approval"], "ask");
    defaults.reasoning = "medium".into();
    defaults.approval = "auto".into();
    assert_eq!(defaults.options().unwrap(), serde_json::json!({"reasoning":"medium","approval":"auto"}));
    defaults.approval = "unknown".into();
    assert!(defaults.options().is_none());
}
