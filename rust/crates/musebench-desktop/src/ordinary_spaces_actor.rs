use super::*;
use std::collections::HashSet;
#[path = "ordinary_spaces_protection.rs"]
mod protection;
pub(super) use musebench_platform::ordinary_profile::SpacesLibrary;
include!("ordinary_spaces_ticket.rs");
impl OrdinaryCodeActor {
    pub fn spaces_request(&self, params: Value) -> Result<SpacesTicket, HostError> {
        if !matches!(
            params.get("operation").and_then(Value::as_str),
            Some("list" | "create" | "select" | "refresh" | "openPage" | "savePage" | "restorePage" | "pageComments" | "comment" | "resolveComment")
        ) || serde_json::to_vec(&params)
            .map_err(|_| HostError::Rejected)?
            .len()
            > 800000
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::Spaces(params, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(SpacesTicket::Bridge(rx))
    }
}
fn exact(v: &Value, k: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == k.len() && k.iter().all(|x| o.contains_key(*x)))
}
fn hash(v: &Value) -> Result<[u8; 32], HostError> {
    let s = v.as_str().ok_or(HostError::UnknownOutcome)?;
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(HostError::UnknownOutcome);
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| HostError::UnknownOutcome)?;
    }
    Ok(out)
}
impl Lane {
    pub(super) fn spaces(&mut self, params: Value, deadline: Instant) -> Result<Value, HostError> {
        if !self.worker.spaces_available() || self.late_work.is_some() {
            return Err(HostError::Rejected);
        }
        let op = params["operation"]
            .as_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        if let Some(result) = self.spaces_library.request_full(&mut self.worker,&params,deadline).map_err(native_error)? {return Ok(result);}
        let mutation = matches!(op.as_str(), "create" | "select" | "savePage" | "restorePage" | "comment" | "resolveComment");
        let expected = if matches!(op.as_str(), "savePage" | "restorePage" | "comment" | "resolveComment") {
            Some(params.clone())
        } else {
            None
        };
        if op != "list" {
            self.worker
                .spaces_prepare_database()
                .map_err(|_| HostError::Rejected)?;
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-spaces-{}", self.sequence);
        let mut request = json!({"protocol":1,"kind":"ordinary-spaces-request","generation":self.generation,"requestId":id,"params":params});
        if let SpacesLibrary::Reviewed(digest) = &self.spaces_library {
            if op != "list" {
                request["initialConnections"] = json!(digest);
            }
        }
        if let SpacesLibrary::Snapshot {digest,database,state}=&self.spaces_library {
            use sha2::{Digest,Sha256};
            let mut sorted=state.clone();sorted.sort_all_objects();
            let bytes=serde_json::to_vec(&sorted).map_err(|_|HostError::Rejected)?;
            request["initialConnections"]=json!(digest);
            request["initialSnapshot"]=json!({"database":database,"state":format!("{:x}",Sha256::digest(bytes)),
                "pageId":state["page"]["id"],"offset":state["discussion"]["offset"],"serial":state["serial"]});
        }
        let frame = Zeroizing::new(encode_frame(&request)?);
        let checking_library = request.get("initialConnections").is_some();
        self.spaces_library = SpacesLibrary::Worker;
        if self.worker.write_frame(&frame, deadline).is_err() {
            if mutation {
                self.worker.spaces_fence_unknown();
            }
            return Err(HostError::UnknownOutcome);
        }
        let mut sequence = 0u64;
        let mut ports = 0u64;
        let mut connections = 0u64;
        let mut keys = HashSet::new();
        let result = (|| loop {
            let mut value = self.receive(deadline)?;
            match value["kind"].as_str() {
                Some("spaces.protection.request") => {
                    let key = value["requestId"]
                        .as_str()
                        .ok_or(HostError::UnknownOutcome)?
                        .to_owned();
                    if keys.len() >= 16 || !keys.insert(key) {
                        return Err(HostError::UnknownOutcome);
                    }
                    let reply = protection::response(&mut value, &self.generation, &id)?;
                    self.worker
                        .write_frame(&reply, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-spaces-publication") => {
                    sequence += 1;
                    if !matches!(op.as_str(), "create" | "select")
                        || sequence > 3
                        || !exact(
                            &value,
                            &[
                                "protocol",
                                "kind",
                                "generation",
                                "requestId",
                                "sequence",
                                "params",
                            ],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != id
                        || value["sequence"] != sequence
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let p = &value["params"];
                    if !exact(
                        p,
                        &[
                            "phase",
                            "tempLeaf",
                            "destinationLeaf",
                            "bytes",
                            "sha256",
                            "expectedSha256",
                        ],
                    ) {
                        return Err(HostError::UnknownOutcome);
                    }
                    let phase = p["phase"].as_str().ok_or(HostError::UnknownOutcome)?;
                    if phase == "port" {
                        ports += 1;
                        if op != "create" || sequence != 1 || ports > 1 {
                            return Err(HostError::UnknownOutcome);
                        }
                    } else if phase == "connections" {
                        connections += 1;
                        if connections > if op == "create" { 2 } else { 1 } {
                            return Err(HostError::UnknownOutcome);
                        }
                    } else {
                        return Err(HostError::UnknownOutcome);
                    }
                    let temp = p["tempLeaf"].as_str().ok_or(HostError::UnknownOutcome)?;
                    let dest = p["destinationLeaf"]
                        .as_str()
                        .ok_or(HostError::UnknownOutcome)?;
                    let bytes = p["bytes"].as_u64().ok_or(HostError::UnknownOutcome)?;
                    let expected = if p["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&p["expectedSha256"])?)
                    };
                    let applied = match self.worker.spaces_publish(
                        phase,
                        temp,
                        dest,
                        bytes,
                        expected,
                        hash(&p["sha256"])?,
                    ) {
                        Ok(()) => true,
                        Err(
                            musebench_platform::ordinary_profile::SpacesPublicationError::Rejected,
                        ) => false,
                        Err(_) => return Err(HostError::UnknownOutcome),
                    };
                    let response = Zeroizing::new(encode_frame(
                        &json!({"protocol":1,"kind":"ordinary-spaces-publication-result","generation":self.generation,"requestId":id,"sequence":sequence,"applied":applied}),
                    )?);
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-spaces-response") => {
                    if value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "result"],
                    ) {
                        if op == "create" && connections != 2 || op == "select" && connections != 1
                        {
                            return Err(HostError::UnknownOutcome);
                        }
                        if let Some(expected) = expected.as_ref() {
                            let result = &value["result"];
                            if result["conflict"] != true && op == "savePage" {
                                let page = &result["page"];
                                let next = if expected["pageId"].is_null() {
                                    Some(1)
                                } else {
                                    expected["expectedRevision"]
                                        .as_u64()
                                        .and_then(|n| n.checked_add(1))
                                };
                                if page["type"] != "note"
                                    || page["title"] != expected["title"]
                                    || page["body"] != expected["body"]
                                    || page["revision"].as_u64() != next
                                    || (!expected["pageId"].is_null()
                                        && page["id"] != expected["pageId"])
                                {
                                    return Err(HostError::UnknownOutcome);
                                }
                            } else if result["conflict"] != true && op == "restorePage" {
                                let expected_head=expected["expectedRevision"].as_u64().and_then(|v| v.checked_add(1));
                                if result["page"]["id"] != expected["pageId"] || result["page"]["type"] != "note" || result["page"]["revision"].as_u64() != expected_head || !result["history"].as_array().is_some_and(|rows| rows.first().is_some_and(|row| row["revision"].as_u64()==expected_head)) { return Err(HostError::UnknownOutcome); }
                            } else if result["conflict"] != true {
                                let confirms = result["discussion"]["items"].as_array().is_some_and(|items|
                                    items.iter().any(|item| match op.as_str() {
                                        "comment" => item["text"] == expected["text"] && item["resolved"] == false
                                            && item["by"] == result["snapshot"]["self"]["name"],
                                        "resolveComment" => item["id"] == expected["commentId"] && item["resolved"] == expected["resolved"],
                                        _ => false,
                                    })
                                );
                                if result["page"]["id"] != expected["pageId"] || !confirms {
                                    return Err(HostError::UnknownOutcome);
                                }
                            }
                        }
                        if !self.worker.spaces_available() {
                            return Err(HostError::UnknownOutcome);
                        }
                        return Ok(value["result"].take());
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "error"],
                    ) && exact(&value["error"], &["code"])
                    {
                        return match value["error"]["code"].as_str() {
                            Some("rejected" | "unavailable") if sequence == 0 => {
                                Err(HostError::Rejected)
                            }
                            Some("stale") if sequence == 0 => Err(HostError::Stale),
                            _ => Err(HostError::UnknownOutcome),
                        };
                    }
                    return Err(HostError::UnknownOutcome);
                }
                _ => return Err(HostError::UnknownOutcome),
            }
        })();
        if mutation && matches!(result, Err(HostError::UnknownOutcome)) {
            self.worker.spaces_fence_unknown();
        }
        if checking_library && matches!(result, Err(HostError::Stale)) {
            self.spaces_library = SpacesLibrary::RefreshRequired;
        }
        result
    }
}
