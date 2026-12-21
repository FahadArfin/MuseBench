use super::*;
include!("saved_tool_activity.rs");
include!("ordinary_saved_prompt_search.rs");
mod command_results {include!("saved_command_results.rs");}
pub(super) mod saved_reports {use super::*;include!("saved_run_report.rs");}
mod links { include!("saved_message_links.rs"); }
mod screenshots { include!("saved_message_image.rs"); }
mod library_reader { include!("ordinary_chat_library_reader.rs"); }
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const CHUNK: usize = 12_000;
const SOURCE_LIMIT: usize = 24_000;
enum Query<'a> {
    Latest,
    Before(&'a str),
    At(&'a str),
    After(&'a str),
    Part(&'a str, &'a str, usize),
}

fn text_field<'a>(v: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    v[key].as_str().filter(|s| {
        !s.is_empty() && s.encode_utf16().count() <= max && !s.chars().any(char::is_control)
    })
}
fn sha(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}
fn path_ref(v: &Value) -> Option<(&str, &str)> {
    let path = text_field(v, "path", 1024)?;
    if path.contains(['\\', ':']) || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return None;
    }
    Some((path, sha(&v["hash"])?))
}
fn refs(info: &Value, key: &str, body: Option<&Value>) -> Option<Value> {
    // A history row, including an explicitly empty field, owns its own metadata.
    info.get(key)
        .or_else(|| body.and_then(|m| m.get(key)))
        .cloned()
}
fn attachment_entries(info: &Value, body: Option<&Value>) -> (Vec<Value>, bool) {
    let mut out = Vec::new();
    let mut incomplete = false;
    let mut files = Vec::new();
    let mut snapshots = Vec::new();
    for (key, is_snapshot) in [("files", false), ("sources", true)] {
        let Some(v) = refs(info, key, body) else {
            continue;
        };
        if v.is_null() {
            continue;
        }
        let Some(items) = v.as_array().filter(|items| items.len() <= 8) else {
            incomplete = true;
            continue;
        };
        let mut seen = BTreeSet::new();
        let mut units = 0;
        for item in items {
            let Some((path, hash)) = path_ref(item) else {
                incomplete = true;
                continue;
            };
            if !seen.insert(path) {
                incomplete = true;
                continue;
            }
            if is_snapshot {
                let Some(text) = item["text"].as_str() else {
                    incomplete = true;
                    continue;
                };
                units += item.to_string().encode_utf16().count();
                if units > SOURCE_LIMIT || format!("{:x}", Sha256::digest(text.as_bytes())) != hash
                {
                    incomplete = true;
                    continue;
                }
                snapshots.push((path.to_owned(), (hash.to_owned(), text.to_owned())));
            } else {
                files.push((path.to_owned(), hash.to_owned()));
            }
        }
    }
    for (path, hash) in files {
        let mut label = json!({"kind":"file","name":path,"hash":hash});
        if let Some(index) = snapshots.iter().position(|(p, _)| *p == path) {
            let (_, (captured, text)) = snapshots.remove(index);
            if hash == captured {
                label["snapshot"] = json!(text);
            } else {
                incomplete = true;
            }
        }
        out.push(label);
    }
    for (path, (hash, text)) in snapshots {
        out.push(json!({"kind":"source","name":path,"hash":hash,"snapshot":text}));
    }
    for key in ["images", "annotations"] {
        let Some(v) = refs(info, key, body) else {
            continue;
        };
        if v.is_null() {
            continue;
        }
        if !super::super::closed_code_composer::valid_history_media(key, &v) {
            incomplete = true;
            continue;
        }
        for item in v.as_array().into_iter().flatten() {
            if key == "images" {
                let mut image = json!({"kind":"image","name":item["name"],"hash":item["id"],"mime":item["mime"],"bytes":item["bytes"]});
                // Older history rows can inherit images from the matching
                // task message. Bind its annotation and label independently.
                image["imageRevision"] = json!(screenshots::stamp(item));
                if let Some(annotation) = item.get("annotation") {
                    image["originalName"] = annotation["source"]["name"].clone();
                    image["marks"] = json!(annotation["marks"].as_array().map_or(0, Vec::len));
                }
                out.push(image);
            } else {
                let target = &item["target"];
                let name = target["title"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .or_else(|| target["tag"].as_str())
                    .unwrap_or("Page selection");
                let mut a = json!({"kind":"annotation","name":name,"note":item["note"]});
                if let Some(styles) = item.get("styleChanges") {
                    a["styles"] = styles.clone();
                }
                out.push(a);
            }
        }
    }
    (out, incomplete)
}
fn task_messages(
    db: &Connection,
    task: &str,
) -> Result<BTreeMap<String, Option<Value>>, ReadError> {
    let raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 AND json_array_length(json,'$.messages')<=150 THEN json_extract(json,'$.messages') END FROM tasks WHERE id=?",[task],|r|r.get(0))?;
    let mut out = BTreeMap::new();
    if let Some(raw) = raw {
        let list: Vec<Value> = serde_json::from_str(&raw).map_err(|_| ReadError::Compatibility)?;
        for m in list {
            if let Some(id) = m["id"].as_str().filter(|id| id.len() <= 800) {
                let entry = out.entry(id.to_owned());
                match entry {
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(Some(m));
                    }
                    std::collections::btree_map::Entry::Occupied(mut e) => {
                        e.insert(None);
                    }
                }
            }
        }
    }
    Ok(out)
}

// Validate every retained JSON value as serde_json would, while avoiding a
// full owned Value tree for messages outside the requested page. Object IDs
// retain the old Value parser's last-member-wins semantics even on duplicates.
struct RetainedId(Option<String>);
impl<'de> serde::Deserialize<'de> for RetainedId {
    fn deserialize<D:serde::Deserializer<'de>>(deserializer:D)->Result<Self,D::Error> {
        use serde::de::{MapAccess,SeqAccess,Visitor};
        struct Probe;
        impl<'de> Visitor<'de> for Probe {
            type Value=RetainedId;
            fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("retained JSON message")}
            fn visit_bool<E:serde::de::Error>(self,_:bool)->Result<Self::Value,E>{Ok(RetainedId(None))}
            fn visit_i64<E:serde::de::Error>(self,_:i64)->Result<Self::Value,E>{Ok(RetainedId(None))}
            fn visit_u64<E:serde::de::Error>(self,_:u64)->Result<Self::Value,E>{Ok(RetainedId(None))}
            fn visit_f64<E:serde::de::Error>(self,v:f64)->Result<Self::Value,E>{
                if !v.is_finite(){return Err(E::custom("invalid JSON number"));} Ok(RetainedId(None))
            }
            fn visit_str<E:serde::de::Error>(self,_:&str)->Result<Self::Value,E>{Ok(RetainedId(None))}
            fn visit_unit<E:serde::de::Error>(self)->Result<Self::Value,E>{Ok(RetainedId(None))}
            fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->Result<Self::Value,A::Error>{
                while seq.next_element::<RetainedId>()?.is_some(){}
                Ok(RetainedId(None))
            }
            fn visit_map<A:MapAccess<'de>>(self,mut map:A)->Result<Self::Value,A::Error>{
                let mut id=None;
                while let Some(key)=map.next_key::<String>()?{
                    if key=="id" {
                        let value:Value=map.next_value()?;
                        id=value.as_str().filter(|id|id.len()<=800).map(str::to_owned);
                    } else {
                        map.next_value::<RetainedId>()?;
                    }
                }
                Ok(RetainedId(id))
            }
        }
        deserializer.deserialize_any(Probe)
    }
}

fn retained_page_messages(raw:&str,ids:&BTreeSet<String>,deadline:Instant)->Result<BTreeMap<String,Option<Value>>,ReadError>{
    // Validate the entire retained array in its original JSON nesting context
    // before selecting any rows. Older pages usually have no retained IDs;
    // those pages can skip the raw-slice pass altogether.
    use serde::de::{DeserializeSeed,Error as _,SeqAccess,Visitor};
    struct Projection(Instant);
    impl<'de> DeserializeSeed<'de> for Projection {
        type Value=Vec<RetainedId>;
        fn deserialize<D:serde::Deserializer<'de>>(self,deserializer:D)->Result<Self::Value,D::Error>{
            deserializer.deserialize_seq(self)
        }
    }
    impl<'de> Visitor<'de> for Projection {
        type Value=Vec<RetainedId>;
        fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("bounded retained message array")}
        fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->Result<Self::Value,A::Error>{
            let mut projected=Vec::new();
            loop {
                if Instant::now()>=self.0{return Err(A::Error::custom("history read expired"));}
                let Some(row)=seq.next_element::<RetainedId>()? else{break;};
                if projected.len()>=150{return Err(A::Error::custom("retained message limit"));}
                projected.push(row);
            }
            Ok(projected)
        }
    }
    let mut parser=serde_json::Deserializer::from_str(raw);
    let projected=Projection(deadline).deserialize(&mut parser).map_err(|_|ReadError::Compatibility)?;
    parser.end().map_err(|_|ReadError::Compatibility)?;
    if !projected.iter().any(|row|row.0.as_ref().is_some_and(|id|ids.contains(id))){return Ok(BTreeMap::new());}
    // Raw slices borrow the bounded task payload. Only requested messages
    // need a fully allocated DOM for attachment/link qualification.
    let list:Vec<&serde_json::value::RawValue>=serde_json::from_str(raw).map_err(|_|ReadError::Compatibility)?;
    if list.len()!=projected.len(){return Err(ReadError::Compatibility);}
    let mut out=BTreeMap::new();
    for (message,RetainedId(id)) in list.into_iter().zip(projected) {
        if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
        let Some(id)=id.filter(|id|ids.contains(id)) else{continue;};
        match out.entry(id){
            std::collections::btree_map::Entry::Vacant(entry)=>{
                entry.insert(Some(serde_json::from_str(message.get()).map_err(|_|ReadError::Compatibility)?));
            }
            std::collections::btree_map::Entry::Occupied(mut entry)=>{entry.insert(None);}
        }
    }
    if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
    Ok(out)
}

fn task_messages_for_page(db:&Connection,task:&str,ids:&BTreeSet<String>,deadline:Instant)->Result<BTreeMap<String,Option<Value>>,ReadError>{
    let raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 AND json_array_length(json,'$.messages')<=150 THEN json_extract(json,'$.messages') END FROM tasks WHERE id=?",[task],|r|r.get(0))?;
    match raw {
        Some(raw)=>retained_page_messages(&raw,ids,deadline),
        None=>Ok(BTreeMap::new()),
    }
}
fn matching_body<'a>(m: &StoredMessage, body: Option<&'a Value>) -> Option<&'a Value> {
    body.filter(|v| {
        let Some(text) = v["text"].as_str() else {
            return false;
        };
        v["role"] == m.role
            && v["at"] == m.info["at"]
            && (text == m.text
                || (v["contextTruncated"] == true || text.encode_utf16().count() >= 16000)
                    && m.text.starts_with(text))
    })
}
fn content(m: &StoredMessage, offset: usize) -> Result<Value, ReadError> {
    // The original node:sqlite text reader projects the prefix before an embedded NUL.
    // The revision still binds the complete SQLite record.
    let text = m.text.split_once('\0').map_or(m.text, |(prefix, _)| prefix);
    let len = text.encode_utf16().count();
    if offset > len || offset % CHUNK != 0 {
        return Err(ReadError::Stale);
    }
    let units: Vec<u16> = text.encode_utf16().skip(offset).take(CHUNK).collect();
    let mut value = json!({"id":m.id,"role":m.role,"revision":m.revision,"offset":offset,"textLength":len,
        "text":String::from_utf16_lossy(&units),"captureTruncated":m.info["captureTruncated"]==true});
    // JavaScript slices are UTF-16 ranges. Isolated surrogate units are retained exactly,
    // while the native display can only represent complete Unicode scalar values.
    if String::from_utf16(&units).is_err() {
        let mut shown = units.clone();
        if shown.first().is_some_and(|c| (0xdc00..=0xdfff).contains(c)) && offset > 0 {
            if let Some(high) = text.encode_utf16().nth(offset - 1) {
                shown.insert(0, high);
            }
        }
        if shown.last().is_some_and(|c| (0xd800..=0xdbff).contains(c)) {
            shown.pop();
        }
        value["textUnits"] = json!(units);
        value["displayText"] = json!(String::from_utf16_lossy(&shown));
    }
    for key in ["at", "turnId"] {
        if let Some(v) = m.info.get(key) {
            value[key] = v.clone();
        }
    }
    Ok(value)
}

// These bounded columns allow an oversize row to remain a navigation anchor
// without materializing its body or presenting the anchor as a content grant.
const HISTORY_PAGE_COLUMNS: &str = "seq,
    CASE WHEN length(CAST(message_id AS BLOB))<=800 THEN message_id END,
    CASE WHEN length(CAST(role AS BLOB))<=16 THEN role END,
    CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
    CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END,
    length(CAST(text AS BLOB)),length(CAST(metadata AS BLOB)),
    typeof(text)='text',typeof(metadata)='text'";

fn history_omission(row: &rusqlite::Row<'_>, task: &str) -> Result<Option<Value>, ReadError> {
    let text_bytes: i64 = row.get(5)?;
    let metadata_bytes: i64 = row.get(6)?;
    if text_bytes < 0 || metadata_bytes < 0 || !row.get::<_, bool>(7)? || !row.get::<_, bool>(8)? {
        return Err(ReadError::Compatibility);
    }
    let oversized = text_bytes > 4 * 1024 * 1024 || metadata_bytes > 1024 * 1024
        || row.get_ref(3)?.as_str().is_ok_and(|s| s.encode_utf16().count() > 1_048_576);
    if !oversized { return Ok(None); }
    let sequence: i64 = row.get(0)?;
    let id = row.get_ref(1)?.as_str().map_err(|_| ReadError::Compatibility)?;
    let role = row.get_ref(2)?.as_str().map_err(|_| ReadError::Compatibility)?;
    if sequence <= 0 || id.is_empty() || id.len() > 800 || id.contains('\0')
        || !matches!(role, "user" | "assistant" | "system") {
        return Err(ReadError::Compatibility);
    }
    // When metadata fits the existing bound, retain its identity and shape
    // checks. Larger metadata remains opaque and cannot authorize content.
    if metadata_bytes <= 1024 * 1024 {
        let raw = row.get_ref(4)?.as_str().map_err(|_| ReadError::Compatibility)?;
        let info: Value = serde_json::from_str(raw).map_err(|_| ReadError::Compatibility)?;
        if info["id"].as_str() != Some(id) || info["role"].as_str() != Some(role)
            || ["at", "turnId"].iter().any(|key| !info[*key].is_null() && info[*key].as_str().is_none_or(|s| s.len() > 1024))
            || !info["captureTruncated"].is_null() && !info["captureTruncated"].is_boolean() {
            return Err(ReadError::Compatibility);
        }
    }
    let mut hash = Sha256::new();
    hash.update(b"MuseBench active omitted history row v1");
    for field in [task, id, role] {
        hash.update((field.len() as u64).to_le_bytes()); hash.update(field.as_bytes());
    }
    hash.update(sequence.to_le_bytes()); hash.update(text_bytes.to_le_bytes()); hash.update(metadata_bytes.to_le_bytes());
    Ok(Some(json!({"id":id,"role":role,"revision":format!("{:x}",hash.finalize()),
        "offset":0,"textLength":0,"text":"","captureTruncated":true,
        "omittedSize":{"textBytes":text_bytes,"metadataBytes":metadata_bytes}})))
}
fn valid_member(db: &Connection, task: &str) -> Result<(), ReadError> {
    check_table(
        db,
        "tasks",
        "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    check_table(db, "chat_history", HISTORY_DDL)?;
    let member:bool=db.query_row("SELECT EXISTS (
        SELECT 1 FROM app, json_each(app.json,'$.tasks') AS item JOIN tasks AS t ON t.id=json_extract(item.value,'$.id')
        WHERE app.id=1 AND t.id=? AND t.id=json_extract(t.json,'$.id') AND json_extract(t.json,'$.projectId')=json_extract(item.value,'$.projectId')
        AND coalesce(json_extract(item.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)
        AND (coalesce(json_extract(t.json,'$.archived'),0)<>1 OR json_extract(app.json,'$.task.id')=t.id)
        AND EXISTS(SELECT 1 FROM json_each(app.json,'$.projects') p WHERE json_extract(p.value,'$.id')=json_extract(t.json,'$.projectId'))
    )",[task],|r|r.get(0))?;
    if !member {
        return Err(ReadError::Stale);
    }
    Ok(())
}
fn query(
    roots: &OrdinarySourceRoots,
    task: &str,
    scope: Query<'_>,
    deadline: Instant,
) -> Result<Option<Value>, ProfileError> {
    let anchor = match scope {
        Query::Latest => None,
        Query::Before(id) | Query::After(id) | Query::At(id) | Query::Part(id, _, _) => Some(id),
    };
    if task.is_empty() || task.len() > 800 || anchor.is_some_and(|s| s.is_empty() || s.len() > 800)
    {
        return Err(ProfileError::InvalidRequest);
    }
    roots.read_bootstrap_task_db(task,deadline,|db|{
        valid_member(db,task)?;
        let seq=anchor.map(|id|db.query_row("SELECT seq FROM chat_history WHERE task_id=? AND message_id=?",params![task,id],|r|r.get::<_,i64>(0)).optional()?.ok_or(ReadError::Stale)).transpose()?.unwrap_or(i64::MAX);
        if let Query::Part(_,revision,offset)=scope{
            return db.query_row(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND seq=?"),params![task,seq],|r|{
                let mut capacity=5*1024*1024;
                Ok(stored_message_for_history(r,&mut capacity,true).and_then(|m|{if m.revision!=revision{return Err(ReadError::Stale);}content(&m,offset)}))
            })?;
        }
        let document_root=links::selected_root(db,task,None)?;
        let forward=matches!(scope,Query::After(_));
        let bound=match scope {Query::After(_)=>"seq>? ORDER BY seq ASC",Query::At(_)=>"seq<=? ORDER BY seq DESC",_=>"seq<? ORDER BY seq DESC"};
        let selected_ids={
            let mut ids=db.prepare(&format!("SELECT CASE WHEN length(CAST(message_id AS BLOB))<=800 THEN message_id END FROM chat_history WHERE task_id=? AND {bound} LIMIT 20"))?;
            let rows=ids.query_map(params![task,seq],|row|row.get::<_,Option<String>>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().flatten().collect::<BTreeSet<_>>()
        };
        let retained=task_messages_for_page(db,task,&selected_ids,deadline)?;
        let mut stmt=db.prepare(&format!("SELECT {HISTORY_PAGE_COLUMNS} FROM chat_history WHERE task_id=? AND {bound} LIMIT 20"))?;
        let mut rows=stmt.query(params![task,seq])?;
        let mut messages=Vec::new();let mut budget=8*1024*1024;let mut output=0;let mut low=i64::MAX;let mut high=i64::MIN;
        while let Some(row)=rows.next()?{
            if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
            // Charge both the raw fields admitted by the SQL bounds and the
            // serialized placeholder against the same budgets as ordinary rows.
            let mut cost = 0;
            for column in [3, 4] {
                match row.get_ref(column)? {
                    rusqlite::types::ValueRef::Text(bytes) => cost += bytes.len(),
                    rusqlite::types::ValueRef::Null => {}
                    _ => return Err(ReadError::Compatibility),
                }
            }
            if !messages.is_empty() && cost > budget { break; }
            if let Some(v) = history_omission(row, task)? {
                budget -= cost;
                output += v.to_string().len();
                if !messages.is_empty() && output > 512 * 1024 { break; }
                let seq:i64=row.get(0)?;low=low.min(seq);high=high.max(seq);
                messages.push(v);
                continue;
            }
            let m=stored_message_for_history(row,&mut budget,true)?;
            let mut v=content(&m,0)?;
            let stored_body = retained.get(m.id);
            if let Some(root) = document_root.as_deref().filter(|_| links::matches_retained(&m, stored_body)) {
                let previews=links::rows(m.text.split('\0').next().unwrap_or(""),root);
                if !previews.is_empty() {
                    v["autoPreviewReady"] = json!(m.role == "assistant" && m.info["captureTruncated"] != true
                        && m.info.get("outcome").is_none_or(|o|o.is_null() || o == "completed"));
                    v["previewLinks"] = Value::Array(previews);
                }
            }
            let (attachments,incomplete)=attachment_entries(&m.info,matching_body(&m,retained.get(m.id).and_then(Option::as_ref)));
            if !attachments.is_empty(){v["attachments"]=Value::Array(attachments);}
            if incomplete{v["unverifiedAttachments"]=json!(true);}
            output+=v.to_string().len();
            if !messages.is_empty() && output>512*1024 {break;}
            let seq:i64=row.get(0)?;low=low.min(seq);high=high.max(seq);
            messages.push(v);
        }
        if !forward{messages.reverse();}
        let (older,newer)=if messages.is_empty(){(false,false)}else{db.query_row("SELECT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND seq<?2), EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND seq>?3)",params![task,low,high],|r|Ok((r.get::<_,bool>(0)?,r.get::<_,bool>(1)?)))?};
        Ok(json!({"contextUsage":crate::native_context_usage::read_task(db,task)?,"before":older.then(||messages.first().and_then(|v|v["id"].as_str())),"after":newer.then(||messages.last().and_then(|v|v["id"].as_str())),"messages":messages}))
    })
}

#[cfg(test)]
mod page_projection_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn oversize_history_row_is_navigation_only_and_preserves_neighbors() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE chat_history(seq INTEGER, task_id TEXT, message_id TEXT, role TEXT, text TEXT, metadata TEXT)").unwrap();
        let insert = |seq:i64,id:&str,text:&str,metadata:&str| {
            db.execute("INSERT INTO chat_history VALUES(?1,'task',?2,'assistant',?3,?4)",params![seq,id,text,metadata]).unwrap();
        };
        insert(1,"before","before",r#"{"id":"before","role":"assistant"}"#);
        let big = "x".repeat(1_048_577);
        insert(2,"large",&big,r#"{"id":"large","role":"assistant"}"#);
        insert(3,"after","after",r#"{"id":"after","role":"assistant"}"#);
        let mut stmt = db.prepare(&format!("SELECT {HISTORY_PAGE_COLUMNS} FROM chat_history WHERE task_id='task' ORDER BY seq")).unwrap();
        let mut rows = stmt.query([]).unwrap();
        let mut observed = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let omission = history_omission(row,"task").unwrap();
            if let Some(value) = omission {
                assert_eq!(value["id"],"large");
                assert_eq!(value["role"],"assistant");
                assert_eq!(value["text"],"");
                assert_eq!(value["textLength"],0);
                assert_eq!(value["captureTruncated"],true);
                assert_eq!(value["omittedSize"]["textBytes"],big.len());
                assert_ne!(value["revision"],history_omission(row,"different-task").unwrap().unwrap()["revision"]);
                let mut budget = 5 * 1024 * 1024;
                assert!(stored_message_for_history(row,&mut budget,true).is_err());
                observed.push("omitted".to_owned());
            } else {
                let mut budget = 5 * 1024 * 1024;
                observed.push(stored_message_for_history(row,&mut budget,true).unwrap().id.to_owned());
            }
        }
        assert_eq!(observed,["before","omitted","after"]);
        drop(rows); drop(stmt);
        db.execute("UPDATE chat_history SET metadata=? WHERE message_id='large'",[r#"{"id":"other","role":"assistant"}"#]).unwrap();
        let result = db.query_row(&format!("SELECT {HISTORY_PAGE_COLUMNS} FROM chat_history WHERE message_id='large'"),[],|row|Ok(history_omission(row,"task"))).unwrap();
        assert!(result.is_err());
        let big_metadata = "x".repeat(1_048_577);
        db.execute("UPDATE chat_history SET metadata=? WHERE message_id='large'",[big_metadata]).unwrap();
        let value = db.query_row(&format!("SELECT {HISTORY_PAGE_COLUMNS} FROM chat_history WHERE message_id='large'"),[],|row|Ok(history_omission(row,"task"))).unwrap().unwrap().unwrap();
        assert_eq!(value["omittedSize"]["metadataBytes"],1_048_577);
        db.execute("UPDATE chat_history SET role='invalid' WHERE message_id='large'",[]).unwrap();
        let result = db.query_row(&format!("SELECT {HISTORY_PAGE_COLUMNS} FROM chat_history WHERE message_id='large'"),[],|row|Ok(history_omission(row,"task"))).unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn retained_history_projection_matches_complete_reader_for_requested_ids() {
        let db=Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)").unwrap();
        let raw=r#"{"messages":[
            {"id":"outside","text":"unrequested"},
            {"id":"outside","id":"wanted","role":"assistant","text":"answer","metadata":{"x":1,"x":2}},
            {"id":"duplicate","text":"one"},{"id":"duplicate","text":"two"},
            {"id":"wanted-again","id":null,"text":"ignored"},
            {"id":"image","role":"user","images":[{"name":"fixture.png","bytes":12}]},
            null,17,[{"id":"nested"}],"scalar"
        ]}"#;
        db.execute("INSERT INTO tasks VALUES('fixture',?)",[raw]).unwrap();
        let ids=BTreeSet::from(["wanted".to_owned(),"duplicate".to_owned(),"wanted-again".to_owned(),"image".to_owned(),"nested".to_owned()]);
        let expected: BTreeMap<_,_>=task_messages(&db,"fixture").unwrap().into_iter().filter(|(id,_)|ids.contains(id)).collect();
        let actual=task_messages_for_page(&db,"fixture",&ids,Instant::now()+Duration::from_secs(5)).unwrap();
        assert_eq!(actual,expected);
        assert_eq!(actual.get("duplicate"),Some(&None));
        assert_eq!(actual.get("wanted").unwrap().as_ref().unwrap()["metadata"]["x"],2);
        assert!(!actual.contains_key("wanted-again"));
        assert!(!actual.contains_key("nested"));
        assert!(task_messages_for_page(&db,"fixture",&BTreeSet::from(["historical-only".to_owned()]),
            Instant::now()+Duration::from_secs(5)).unwrap().is_empty());
    }

    #[test]
    fn retained_history_projection_rejects_malformed_unrequested_values() {
        let ids=BTreeSet::from(["wanted".to_owned()]);
        for raw in [r#"[{"id":"outside","text":"\ud800"}]"#,r#"[{"id":"outside","value":1e9999}]"#,
            r#"[{"id":"outside","text":}]"#,r#"{"id":"outside"}"#] {
            assert!(serde_json::from_str::<Vec<Value>>(raw).is_err());
            assert!(retained_page_messages(raw,&ids,Instant::now()+Duration::from_secs(5)).is_err());
        }
    }
}
impl OrdinarySourceRoots {
    pub(crate) fn read_complete_saved_reply(&self,project:&str,task:&str,id:&str,revision:&str,deadline:Instant)->Result<Option<String>,ProfileError>{
        self.read_complete_saved_message(project,task,id,revision,"assistant",deadline)
    }
    pub(crate) fn read_complete_saved_message(&self,project:&str,task:&str,id:&str,revision:&str,role:&str,deadline:Instant)->Result<Option<String>,ProfileError>{
        self.read_bound_message(project,task,id,revision,role,deadline,|m| {
            if m.info["captureTruncated"]==true{return Err(ReadError::Stale);}
            Ok(m.text.split_once('\0').map_or(m.text,|(prefix,_)|prefix).to_owned())
        })
    }
    pub(crate) fn verify_saved_reply(&self,project:&str,task:&str,id:&str,revision:&str,deadline:Instant)->Result<Option<()>,ProfileError>{
        self.read_bound_message(project,task,id,revision,"assistant",deadline,|_|Ok(()))
    }
    fn read_bound_message<T>(&self,project:&str,task:&str,id:&str,revision:&str,role:&str,deadline:Instant,read:impl FnOnce(&StoredMessage<'_>)->Result<T,ReadError>)->Result<Option<T>,ProfileError>{
        if id.is_empty() || id.len()>800 || task.is_empty() || task.len()>800 || revision.len()!=64 {return Err(ProfileError::InvalidRequest);}
        self.read_bootstrap_task_db(task,deadline,|db|{
            valid_member(db,task)?;
            let selected:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM app WHERE id=1 AND json_extract(json,'$.activeProject.id')=?1 AND json_extract(json,'$.task.projectId')=?1 AND json_extract(json,'$.task.id')=?2)",params![project,task],|r|r.get(0))?;
            if !selected{return Err(ReadError::Stale);}
            db.query_row(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=?"),params![task,id],|r|{
                let mut budget=5*1024*1024;
                Ok(stored_message_for_history(r,&mut budget,true).and_then(|m|{
                    if m.id!=id || m.role!=role || m.revision!=revision {return Err(ReadError::Stale);}
                    read(&m)
                }))
            })?
        })
    }
    pub(crate) fn read_bootstrap_history_page(
        &self,
        task: &str,
        before: Option<&str>,
        include_anchor: bool,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let scope = match before {
            Some(id) if include_anchor => Query::At(id),
            Some(id) => Query::Before(id),
            None => Query::Latest,
        };
        query(self, task, scope, deadline)
    }
    pub(crate) fn read_bootstrap_history_after(
        &self,
        task: &str,
        after: &str,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        query(self, task, Query::After(after), deadline)
    }
    pub(crate) fn read_bootstrap_history_part(
        &self,
        task: &str,
        message: &str,
        revision: &str,
        offset: usize,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        query(self, task, Query::Part(message, revision, offset), deadline)
    }
}
