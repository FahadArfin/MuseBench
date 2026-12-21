use super::*;

impl Handshake {
    /// The Windows session owner calls this only inside the held user-send admission.
    pub fn select_primary_model(
        &mut self,
        live: &crate::msp_pending::PendingState,
        session: &str,
        command: &str,
        id: &str,
        profile: Option<&str>,
    ) -> Result<Vec<u8>, Error> {
        let opening = self
            .opening
            .as_ref()
            .filter(|o| o.undisturbed())
            .ok_or(Error::State)?;
        if !self.opened_verified || self.queue.pending()
            || !matches!(self.phase, Phase::Listed)
            || self.result.is_some()
            || opening.identity()?.0 != session
            || live.session_id() != session
            || live.active_turn().is_some()
            || live.has_pending()
        {
            return Err(Error::State);
        }
        if id.len() > 200
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            || profile.is_some_and(|v| v.len() > 4096 || v.chars().any(char::is_control))
        {
            return Err(Error::Protocol);
        }
        self.children.remember_command(command)?;
        let mut model = serde_json::json!({"modelId":id,"providerId":"meta"});
        if let Some(profile) = profile.filter(|v| !v.is_empty()) {
            model["profileId"] = serde_json::json!(profile);
        }
        self.request(
            "session/setModel",
            serde_json::json!({"sessionId":session,"commandId":command,"model":model}),
            ReadKind::SetModel(command.into()),
        )
    }
}
