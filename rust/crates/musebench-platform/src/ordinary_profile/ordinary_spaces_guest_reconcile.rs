// Keep the command bound to what the user actually reviewed. Refreshing
// the catalog may reveal a new page or comment, never a new write target.
fn reviewed_edit_fields(view: &Value, p: &Value) -> Result<Value, SpacesRequestError> {
    use SpacesRequestError::{Rejected, Stale};
    let op = p["operation"].as_str().ok_or(Rejected)?;
    let fields = match op {
        "savePage" if exact(p, &["operation", "serial", "pageId", "expectedRevision", "title", "body"]) =>
            json!({"pageId":p["pageId"], "expectedRevision":p["expectedRevision"], "title":p["title"], "body":p["body"]}),
        "restorePage" if exact(p, &["operation", "serial", "pageId", "expectedRevision", "revision"]) =>
            json!({"pageId":p["pageId"], "expectedRevision":p["expectedRevision"], "revision":p["revision"]}),
        "comment" if exact(p, &["operation", "serial", "pageId", "text"]) =>
            json!({"pageId":p["pageId"], "text":p["text"]}),
        "resolveComment" if exact(p, &["operation", "serial", "pageId", "commentId", "resolved"]) =>
            json!({"pageId":p["pageId"], "commentId":p["commentId"], "resolved":p["resolved"]}),
        _ => return Err(Rejected),
    };
    let editor = matches!(view["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"));
    let changes_page = matches!(op, "savePage" | "restorePage");
    if !editor && (changes_page || view["snapshot"]["self"]["role"] != "commenter") {
        return Err(Rejected);
    }
    if op == "savePage" && p["pageId"].is_null() && p["expectedRevision"].is_null() {
        return Ok(fields);
    }
    if !p["pageId"].is_string() || p["pageId"] != view["page"]["id"]
        || changes_page && p["expectedRevision"] != view["page"]["revision"]
    {
        return Err(Stale);
    }
    if op == "savePage" && view["page"]["type"] != "note" {
        return Err(Rejected);
    }
    if op == "restorePage" && !view["history"].as_array().is_some_and(|rows| {
        rows.iter().skip(1).any(|r| r["revision"] == p["revision"])
    }) {
        return Err(Stale);
    }
    if op == "resolveComment" && !reviewed_comment(view, p).is_some_and(|row| {
        row["canResolve"] == true && row["resolved"].as_bool().zip(p["resolved"].as_bool())
            .is_some_and(|(before, after)| before != after)
    }) {
        return Err(Stale);
    }
    Ok(fields)
}

fn reviewed_comment<'a>(view: &'a Value, request: &Value) -> Option<&'a Value> {
    view["discussion"]["items"].as_array()?.iter().find(|row| row["id"] == request["commentId"])
}

// Called only with the original validated command and a freshly authenticated
// read of the same page and offset. A changed target needs a new user action.
fn guest_target_changed(before: &Value, fresh: &Value, request: &Value) -> Result<bool, SpacesRequestError> {
    if before["serial"] != fresh["serial"] || before["conflict"] != false
        || fresh["conflict"] != false || before["page"]["id"] != fresh["page"]["id"]
        || before["discussion"]["offset"] != fresh["discussion"]["offset"]
    {
        return Err(SpacesRequestError::Stale);
    }
    if request["operation"] == "savePage" && request["pageId"].is_null() {
        return Ok(false);
    }
    Ok(before["page"]["revision"] != fresh["page"]["revision"]
        || request["operation"] == "resolveComment"
            && reviewed_comment(before, request) != reviewed_comment(fresh, request))
}

impl OrdinaryLocalSpaces {
    fn guest_page_conflict(
        &mut self,
        mut session: GuestSession,
        mut latest: Value,
        hash: Option<String>,
    ) -> Result<Value, SpacesRequestError> {
        let serial = session.view["serial"].as_u64().ok_or(SpacesRequestError::Stale)?;
        latest["serial"] = json!(serial + 1);
        latest["conflict"] = Value::Bool(true);
        session.reviewed_people = None;
        session.record(&latest, hash);
        session.view = latest.clone();
        self.guest_session = Some(session);
        Ok(latest)
    }
}
