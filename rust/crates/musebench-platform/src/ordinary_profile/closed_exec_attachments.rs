use super::*;
pub use super::super::super::DraftFileRow as SavedTurnFile;
use super::super::super::draft_files::allowed_path as safe_path;
pub(in super::super) fn references(draft:&Value) -> Result<Vec<SavedTurnFile>> {
    super::super::super::draft_files::references(draft)
}
fn size(rows:&[Value])->Result<()>{
    let mut total=0;
    for row in rows{total+=serde_json::to_string(row).map_err(|_|Unsupported)?.encode_utf16().count();if total>24000{return Err(Unsupported);}}
    Ok(())
}
pub(super) fn capture(files:&Value,refs:&[SavedTurnFile])->Result<Vec<Value>>{
    let mut rows=Vec::new();
    for r in refs{
        let item=files.get(&r.path).ok_or(Stale)?;
        if item["binary"]!=false || item["hash"]!=r.hash{return Err(Stale);}
        let text=item["text"].as_str().ok_or(Unsupported)?;
        if digest(text)!=r.hash{return Err(Stale);}
        rows.push(json!({"path":r.path,"hash":r.hash,"text":text}));
    }
    size(&rows)?;Ok(rows)
}
pub(super) fn history(message:&Value)->Result<Vec<Value>>{
    let Some(original)=message.get("sources").filter(|v|!v.is_null()) else{return Ok(Vec::new())};
    let original=original.as_array().filter(|a|a.len()<=8).ok_or(Unsupported)?;
    let mut rows=Vec::new();
    for item in original{
        let path=item["path"].as_str().filter(|s|safe_path(s)).ok_or(Unsupported)?;
        let text=item["text"].as_str().ok_or(Unsupported)?;
        let hash=item["hash"].as_str().ok_or(Unsupported)?;
        if !item.as_object().is_some_and(|o|o.len()==3) || text.contains('\0') || digest(text)!=hash {return Err(Unsupported);}
        rows.push(json!({"path":path,"hash":hash,"text":text}));
    }
    size(&rows)?;Ok(rows)
}
include!("closed_exec_saved_sources.rs");
pub(super) fn sorted(rows:&[Value])->Vec<&Value>{
    let mut sorted=rows.iter().collect::<Vec<_>>();
    sorted.sort_by(|a,b|a["path"].as_str().unwrap().encode_utf16().cmp(b["path"].as_str().unwrap().encode_utf16()));
    sorted
}
