use super::{library, listener, notes};
use serde_json::{json, Value};
use std::collections::HashSet;

fn text(value: &Value, limit: usize, empty: bool) -> Option<&str> {
    notes::text(value, limit, empty).ok()
}
fn id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| library::uuid(s))
}
fn revision(v: &Value) -> Option<u64> {
    v.as_u64()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
}
fn date(v: &Value) -> Option<&str> {
    text(v, 39, true)
}

// The original hub only appends pages, revisions and comments. It can
// change a comment's resolution, but cannot rewrite an existing revision.
// Compare validated projections, including the overlap of the two windows.
pub(super) fn continues(before: &Value, after: &Value) -> bool {
    let old = &before["snapshot"];
    let new = &after["snapshot"];
    if before["activeId"] != after["activeId"]
        || before["spaces"] != after["spaces"]
        || old["space"] != new["space"]
        || old["self"] != new["self"]
    {
        return false;
    }
    let (Some(prior), Some(catalog)) = (old["pages"].as_array(), new["pages"].as_array()) else {
        return false;
    };
    if !prior.iter().all(|page| catalog.iter().any(|current| {
        page["id"] == current["id"] && (page == current
            || revision(&current["revision"]) > revision(&page["revision"]))
    })) {
        return false;
    }
    let prior = &before["page"];
    let current = &after["page"];
    if !prior.is_object() || prior["id"] != current["id"] {
        return true;
    }
    let Some(added) = revision(&current["revision"]).zip(revision(&prior["revision"]))
        .and_then(|(head, base)| head.checked_sub(base)) else { return false; };
    let (Some(old_rows), Some(rows)) = (before["history"].as_array(), after["history"].as_array()) else {
        return false;
    };
    let appended = added.min(30) as usize;
    if (added == 0 && current != prior)
        || rows.len() != (old_rows.len() + appended).min(30)
        || rows[appended..] != old_rows[..old_rows.len().min(30 - appended)]
    {
        return false;
    }
    let old = &before["discussion"];
    let new = &after["discussion"];
    if old["total"].as_u64() > new["total"].as_u64() {
        return false;
    }
    if old["offset"] != new["offset"] {
        return true;
    }
    let (Some(prior), Some(items)) = (old["items"].as_array(), new["items"].as_array()) else {
        return false;
    };
    prior.len() <= items.len() && prior.iter().zip(items).all(|(a, b)| {
        ["id", "text", "by", "createdAt", "canResolve"].iter().all(|k| a[*k] == b[*k])
    })
}

// Verify the new head and the retained history the guest reviewed. The
// original hub appends one revision and keeps the most recent thirty.
pub(super) fn authored_revision(before: &Value, after: &Value) -> bool {
    let page = &after["page"];
    let Some(history) = after["history"].as_array() else { return false; };
    let Some(head) = history.first() else { return false; };
    if before["snapshot"]["self"] != after["snapshot"]["self"]
        || page["updatedBy"] != before["snapshot"]["self"]["name"]
        || head["by"] != page["updatedBy"] || head["at"] != page["updatedAt"]
        || head["revision"] != page["revision"] || head["title"] != page["title"]
    {
        return false;
    }
    if page["revision"] == 1 {
        return history.len() == 1 && before["snapshot"]["pages"].as_array()
            .is_some_and(|rows| rows.iter().all(|p| p["id"] != page["id"]));
    }
    if before["page"]["id"] == page["id"] {
        let Some(prior) = before["history"].as_array() else { return false; };
        return history[1..] == prior[..prior.len().min(29)];
    }
    // Work may replace an existing target from the catalog without its
    // history being open. Check its previous title and revision in the index.
    history.get(1).is_some_and(|prior| {
        before["snapshot"]["pages"].as_array().is_some_and(|rows| {
            rows.iter().any(|p| p["id"] == page["id"] && p["revision"] == prior["revision"]
                && p["title"] == prior["title"] && p["updatedBy"] == prior["by"]
                && p["updatedAt"] == prior["at"])
        })
    })
}

pub(super) fn accepted(
    op: &str,
    p: &Value,
    before: &Value,
    receipt: &Value,
    after: &Value,
) -> bool {
    let space = &before["snapshot"];
    if before["activeId"] != after["activeId"]
        || space["self"] != after["snapshot"]["self"]
        || space["space"]["id"] != after["snapshot"]["space"]["id"]
    {
        return false;
    }
    let current = &after["page"];
    let author = &space["self"]["name"];
    match op {
        "savePage" | "restorePage" => {
            let new = op == "savePage" && p["pageId"].is_null();
            let Some(id) = id(&receipt["pageId"]) else {
                return false;
            };
            if current["id"] != id || !authored_revision(before, after) {
                return false;
            }
            if new {
                if current["revision"] != 1 {
                    return false;
                }
            } else if p["pageId"] != id
                || p["expectedRevision"]
                    .as_u64()
                    .and_then(|n| n.checked_add(1))
                    != current["revision"].as_u64()
            {
                return false;
            }
            if op == "savePage" {
                return current["type"] == "note" && current["body"] == p["body"] && current["title"] == p["title"];
            }
            before["history"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|r| r["revision"] == p["revision"] && r["title"] == current["title"])
            })
        }
        "comment" => {
            let Some(comment) = id(&receipt["commentId"]) else {
                return false;
            };
            current["id"] == p["pageId"]
                && current == &before["page"] && after["history"] == before["history"]
                && before["discussion"]["items"].as_array().is_some_and(|rows| rows.iter().all(|c| c["id"] != comment))
                && before["discussion"]["total"]
                    .as_u64()
                    .and_then(|n| n.checked_add(1))
                    == after["discussion"]["total"].as_u64()
                && after["discussion"]["items"].as_array().is_some_and(|rows| {
                    rows.iter().any(|c| {
                        c["id"] == comment
                            && c["by"] == *author
                            && c["text"] == p["text"]
                            && c["resolved"] == false
                            && c["canResolve"] == true
                    })
                })
        }
        "resolveComment" => {
            let Some(mut expected) = before["discussion"]["items"].as_array()
                .and_then(|rows| rows.iter().find(|c| c["id"] == p["commentId"] && c["canResolve"] == true)).cloned()
            else { return false; };
            expected["resolved"] = p["resolved"].clone();
            receipt["ok"] == true
                && current["id"] == p["pageId"]
                && current == &before["page"] && after["history"] == before["history"]
                && before["discussion"]["total"] == after["discussion"]["total"]
                && after["discussion"]["items"].as_array().is_some_and(|rows| rows.contains(&expected))
        }
        _ => false,
    }
}
fn role(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| matches!(*s, "owner" | "editor" | "commenter" | "viewer"))
}
fn member(v: &Value) -> Option<Value> {
    Some(
        json!({"id":id(&v["id"])?,"name":text(&v["name"],100,false)?,"role":role(&v["role"])?,"joinedAt":date(&v["joinedAt"])?}),
    )
}
fn summary(v: &Value) -> Option<Value> {
    Some(
        json!({"id":id(&v["id"])?,"title":text(&v["title"],160,false)?,"type":v["type"].as_str().filter(|s|matches!(*s,"note"|"artifact"))?,
    "revision":revision(&v["revision"])?,"updatedAt":date(&v["updatedAt"])?,"updatedBy":text(&v["updatedBy"],100,true)?}),
    )
}
fn rows(
    value: &Value,
    max: usize,
    mut parse: impl FnMut(&Value) -> Option<Value>,
) -> Option<Vec<Value>> {
    let input = value.as_array()?;
    if input.len() > max {
        return None;
    }
    let mut seen = HashSet::new();
    input
        .iter()
        .map(|v| {
            if !seen.insert(id(&v["id"])?) {
                return None;
            }
            parse(v)
        })
        .collect()
}
pub(super) fn people(snapshot: &Value) -> Option<Value> {
    let self_member = member(&snapshot["self"])?;
    let members = rows(&snapshot["members"], 100, member)?;
    if !members.contains(&self_member) {
        return None;
    }
    let invites = rows(&snapshot["invites"], 200, |i| {
        Some(
            json!({"id":id(&i["id"])?,"role":role(&i["role"]).filter(|r|*r!="owner")?,
        "used":i["used"].as_bool()?,"revoked":i["revoked"].as_bool()?,"expiresAt":date(&i["expiresAt"])?}),
        )
    })?;
    if self_member["role"] != "owner" && !invites.is_empty() {
        return None;
    }
    Some(json!({"members":members,"invites":invites}))
}
pub(super) fn artifact(page: &Value, page_id: &str, expected: u64) -> Option<Value> {
    let s = summary(&page["page"])?;
    if s["id"] != page_id || s["revision"] != expected || s["type"] != "artifact" {
        return None;
    }
    listener::validated_artifact(&page["page"]["artifact"]).ok()
}
pub(super) fn view(
    library: &Value,
    membership: &str,
    space: &str,
    snapshot: &Value,
    page: Option<&Value>,
    offset: usize,
    serial: u64,
) -> Option<Value> {
    if !library::uuid(membership)
        || id(&snapshot["space"]["id"])? != space
        || serial > 9_007_199_254_740_991
        || !offset.is_multiple_of(5)
        || offset >= 200
    {
        return None;
    }
    let name = text(&snapshot["space"]["name"], 100, false)?;
    let mut spaces = rows(&library["spaces"], 100, |s| {
        let mut row = json!({"id":id(&s["id"])?,"name":text(&s["name"],100,false)?});
        if s["guest"] == true {
            row["guest"] = true.into();
            // Only an exact canonical origin from the saved membership is public.
            if let Some(origin) = s["origin"].as_str().filter(|origin|
                super::guest_transport::canonical_origin(origin).as_deref() == Some(*origin)) {
                row["origin"] = json!(origin);
            }
        }
        Some(row)
    })?;
    spaces.iter_mut().find(|r| r["id"] == membership)?["name"] = json!(name);
    people(snapshot)?;
    let index = json!({"space":{"id":space,"name":name,"description":text(&snapshot["space"]["description"],2000,true)?,"createdAt":date(&snapshot["space"]["createdAt"])?},"self":member(&snapshot["self"])?,"pages":rows(&snapshot["pages"],100,summary)?});
    let mut state = json!({"serial":serial,"activeId":membership,"spaces":spaces,"snapshot":index,"page":null,"history":[],"discussion":{"offset":0,"total":0,"items":[]},"conflict":false});
    if let Some(raw) = page {
        let mut selected = summary(&raw["page"])?;
        if !state["snapshot"]["pages"].as_array()?.contains(&selected)
        {
            return None;
        }
        if selected["type"] == "note" {
            selected["body"] = json!(text(&raw["page"]["body"], 100000, true)?);
        } else {
            // Match the local projection. Reading an artifact for Work is a
            // separate, revision-bound transfer with its own copy capability.
            listener::validated_artifact(&raw["page"]["artifact"]).ok()?;
        }
        let comments = rows(&raw["comments"], 200, |c| {
            Some(
                json!({"id":id(&c["id"])?,"text":text(&c["text"],4000,false)?,"by":text(&c["by"],100,false)?,
            "createdAt":date(&c["createdAt"])?,"resolved":c["resolved"].as_bool()?,"canResolve":c["canResolve"].as_bool()?}),
            )
        })?;
        if offset > 0 && offset >= comments.len() {
            return None;
        }
        let total = comments.len();
        let history = raw["history"].as_array()?;
        if history.len() > 30 || history.is_empty() {
            return None;
        }
        let mut previous = revision(&selected["revision"])?.checked_add(1)?;
        let history=history.iter().map(|entry|{
            let n=revision(&entry["revision"])?;
            if n!=previous.checked_sub(1)?{return None;}previous=n;
            Some(json!({"revision":n,"title":text(&entry["title"],160,false)?,"by":text(&entry["by"],100,false)?,"at":date(&entry["at"])?}))
        }).collect::<Option<Vec<_>>>()?;
        if history[0]["title"] != selected["title"]
            || history[0]["by"] != selected["updatedBy"]
            || history[0]["at"] != selected["updatedAt"]
        {
            return None;
        }
        state["page"] = selected;
        if raw["canReadRevision"] == true
            && matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))
        {
            state["snapshot"]["canReadRevision"] = true.into();
        }
        state["history"] = json!(history);
        state["discussion"] = json!({"offset":offset,"total":total,"items":comments.into_iter().skip(offset).take(5).collect::<Vec<_>>()});
    } else if offset != 0 {
        return None;
    }
    Some(state)
}
