/// A retry is a read-only observation from the current foreground turn.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RetryNotice {
    kind: &'static str,
    next: u64,
    max: u64,
    delay: u64,
}

fn retry_count(value: &Value) -> Option<u64> {
    // JSON numbers enter the original SDK as JavaScript Numbers, including 1.0.
    let n = value.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n))
        .then_some(n as u64)
}

impl RetryNotice {
    fn read(method: &str, p: &Value) -> Option<Self> {
        let kind = match method {
            "turn/modelRetryScheduled" => "model",
            "turn/retryScheduled" => "turn",
            _ => return None,
        };
        Self::session_record(p)?;
        let attempt = retry_count(&p["attempt"])?;
        let next = retry_count(&p["nextAttempt"])?;
        let max = retry_count(&p["maxAttempts"])?;
        let delay = retry_count(&p["retryDelayMs"])?;
        (attempt > 0 && attempt < next && next <= max)
            .then_some(Self { kind, next, max, delay })
    }

    fn session_record(p: &Value) -> Option<()> {
        let source = &p["sourceRange"];
        let id = |v: &Value| {
            v.as_str()
                .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 512)
        };
        let first = &source["first"];
        let last = &source["last"];
        let seq = retry_count(&first["sequence"])?;
        (source["stream"]["kind"] == "session"
            && id(&source["stream"]["id"])
            && source["stream"]["id"] == p["sessionId"]
            && id(&first["id"])
            && first["id"] == last["id"]
            && retry_count(&last["sequence"])? == seq)
            .then_some(())
    }
    fn text(&self) -> String {
        let digits = self.delay.to_string();
        let mut delay = String::with_capacity(digits.len() + 5);
        for (index, digit) in digits.bytes().enumerate() {
            if index > 0 && (digits.len() - index) % 3 == 0 {
                delay.push(',');
            }
            delay.push(char::from(digit));
        }
        format!("Muse scheduled a {} retry · attempt {} of {} · scheduled delay {} ms. Remaining delay unknown.",self.kind,self.next,self.max,delay)
    }
}

#[derive(Clone, Debug)]
pub struct InteractiveRetryView {
    actor: Arc<()>,
    root: String,
    notice: Option<RetryNotice>,
}
impl InteractiveRetryView {
    pub fn is_current(&self, peer: &InteractiveMspSession, owned_root: Option<&str>) -> bool {
        peer.turn_owner().matches_actor(&self.actor) && owned_root == Some(self.root.as_str())
    }
    pub fn text(&self) -> Option<String> {
        self.notice.as_ref().map(RetryNotice::text)
    }
}

impl PrimaryTracker {
    fn set_retry(&mut self, notice: Option<RetryNotice>) {
        if self.retry != notice {
            self.retry = notice;
            self.retry_changed = true;
        }
    }
    fn publish_retry(&mut self) -> Result<(), ProcessError> {
        if self.retry_changed {
            let actor = match (&self.receipt, &self.resumed) {
                (Some(receipt), None) => receipt.owner.actor(),
                (None, Some(target)) => target.actor.clone(),
                _ => return Err(ProcessError::Rejected),
            };
            let root = self
                .report
                .owned
                .first()
                .ok_or(ProcessError::Rejected)?
                .clone();
            let update = InteractiveRetryView {
                actor,
                root,
                notice: self.retry.clone(),
            };
            self.events
                .as_ref()
                .ok_or(ProcessError::Rejected)?
                .try_send(InteractiveMspEvent::NativeRetry(update))
                .map_err(|_| ProcessError::Disconnected)?;
            self.retry_changed = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn retry_status_requires_a_single_original_session_record_and_exact_count_bounds() {
        let valid = json!({"sessionId":"parent","attempt":2,"nextAttempt":3,"maxAttempts":8,"retryDelayMs":12345,
            "sourceRange":{"stream":{"kind":"session","id":"parent"},"first":{"id":"observed","sequence":42},"last":{"id":"observed","sequence":42}},
            "errorKind":"private detail"});
        assert_eq!(RetryNotice::read("turn/retryScheduled",&valid).unwrap().text(),
            "Muse scheduled a turn retry · attempt 3 of 8 · scheduled delay 12,345 ms. Remaining delay unknown.");
        for (pointer, new_value) in [
            ("/attempt", json!(0)),
            ("/attempt", json!(0.125)),
            ("/nextAttempt", json!(2)),
            ("/maxAttempts", json!(2)),
            ("/maxAttempts", json!(9_007_199_254_740_992_u64)),
            ("/retryDelayMs", json!(-2)),
            ("/retryDelayMs", json!("5")),
            ("/sourceRange/stream/id", json!("other")),
            ("/sourceRange/stream/kind", json!("task")),
            ("/sourceRange/last/id", json!("unrelated")),
            ("/sourceRange/last/sequence", json!(43)),
        ] {
            let mut altered = valid.clone();
            *altered.pointer_mut(pointer).unwrap() = new_value;
            assert!(
                RetryNotice::read("turn/retryScheduled", &altered).is_none(),
                "{pointer}"
            );
        }
    }
}
