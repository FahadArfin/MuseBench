use super::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrimaryAck {
    Accepted(String),
    Unknown,
}
impl PrimaryAck {
    pub(super) fn read(command: &str, frame: &Value) -> Self {
        let ack = &frame["result"];
        if ack["commandId"] == command
            && ack["status"] == "accepted"
            && ack["disposition"] == "started"
            && ack["startedNewTurn"] == true
        {
            if let Some(turn) = ack["turnId"].as_str().filter(|s| {
                !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
            }) {
                return Self::Accepted(turn.to_owned());
            }
        }
        Self::Unknown
    }
}
/// Shared image limits for a new primary turn and a correction to the active turn.
/// Callers decide whether to normalize whitespace in their text.
pub(super) fn turn_input(text: &str, images: &[(String, String)]) -> Result<Vec<Value>, Error> {
    if images.len() > 4 { return Err(Error::Capacity); }
    let mut input = vec![serde_json::json!({"type":"text","text":text})];
    let mut remaining = 7 * 1024 * 1024;
    for (mime, encoded) in images {
        let length = crate::app_control::canonical_base64_size(encoded, remaining).ok_or(Error::Protocol)?;
        if !(8..=remaining).contains(&length) || !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp") {
            return Err(Error::Protocol);
        }
        remaining -= length;
        input.push(serde_json::json!({"type":"image","mediaType":mime,"base64Data":encoded}));
    }
    Ok(input)
}
impl Handshake {
    /// The caller must also prove the durable selected task and the currently selected model.
    pub fn start_idle_primary(
        &mut self,
        live: &crate::msp_pending::PendingState,
        session: &str,
        command: &str,
        text: &str,
        reasoning: &str,
    ) -> Result<Vec<u8>, Error> {
        self.start_primary_with_images(live,session,command,text,reasoning,&[])
    }
    pub fn start_primary_with_images(&mut self,live:&crate::msp_pending::PendingState, session:&str,command:&str,
        text:&str,reasoning:&str,images:&[(String,String)])->Result<Vec<u8>,Error>{
        let open = self
            .opening
            .as_ref()
            .filter(|o| o.undisturbed())
            .ok_or(Error::State)?;
        if !self.opened_verified || self.queue.pending()
            || !matches!(self.phase, Phase::Listed)
            || self.result.is_some()
            || open.identity()?.0 != session
            || live.session_id() != session
            || live.active_turn().is_some()
            || live.has_pending()
        {
            return Err(Error::State);
        }
        if text.is_empty()
            || source_trim(text).is_empty()
            || text.encode_utf16().count() > 64000
            || !matches!(
                reasoning,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
            )
        {
            return Err(Error::Protocol);
        }
        // The controller hashes the original prepared prompt. The runtime trims the
        // final wire text just before the pinned session adapter receives it.
        let input = turn_input(source_trim(text), images)?;
        self.children.remember_command(command)?;
        self.request(
            "turn/start",
            serde_json::json!({"sessionId":session,"commandId":command,
            "input":input,"reasoningEffort":reasoning}),
            ReadKind::Primary(command.into()),
        )
    }
}
