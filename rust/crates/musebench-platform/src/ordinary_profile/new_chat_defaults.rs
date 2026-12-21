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
        // App.beginNewChat seeds the renderer options with DEFAULT_CHAT_MODEL and these two preferences.
        self.valid().then(|| serde_json::json!({"model":"muse-spark-1.3","reasoning":self.reasoning,"approval":self.approval}))
    }
}
