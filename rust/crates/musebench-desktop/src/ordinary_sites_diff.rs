//! Read-only differences are calculated on the Sites actor. Both sides are
//! scanned from the bundles pinned by the comparison, including the UTF-8 BOM.
use super::*;

fn source(bytes: &[u8], hash: &str, path: &str, deadline: Instant) -> Result<Option<String>,HostError> {
    let mut found = None;
    sites_bundle::scan_editor(bytes,hash,None,|name,data,_| {
        if Instant::now() >= deadline { return None; }
        if name == path {
            found = Some(std::str::from_utf8(data).ok()?.to_owned());
        }
        Some(())
    }).ok_or(HostError::Stale)?;
    Ok(found)
}

fn lines(before: &str, after: &str) -> (String,Vec<String>) {
    use similar::ChangeTag;
    let diff = similar::TextDiff::from_lines(before,after);
    let groups = diff.grouped_ops(2);
    let mut pages = Vec::new();
    let mut page = String::new();
    let mut rows = 0;
    let mut append = |line: String| {
        if rows >= 48 || page.len()+line.len() > 6144 {
            pages.push(std::mem::take(&mut page));
            rows = 0;
        }
        if rows > 0 { page.push('\n'); }
        page.push_str(&line);
        rows += 1;
    };
    let (mut added,mut removed) = (0,0);
    for (index,group) in groups.iter().enumerate() {
        append(format!("Change {} of {}",index+1,groups.len()));
        for operation in group {
            for change in diff.iter_changes(operation) {
                let tag = match change.tag() {
                    ChangeTag::Equal => " ",
                    ChangeTag::Delete => { removed += 1; "−" }
                    ChangeTag::Insert => { added += 1; "+" }
                };
                let number = |line:Option<usize>|line.map(|n|(n+1).to_string()).unwrap_or_default();
                let left = number(change.old_index());
                let right = number(change.new_index());
                let original = change.value();
                let (text,ending) = if let Some(s) = original.strip_suffix("\r\n") {
                    (s,"CRLF")
                } else if let Some(s) = original.strip_suffix('\n') {
                    (s,"LF")
                } else if let Some(s) = original.strip_suffix('\r') {
                    (s,"CR")
                } else {
                    (original,"end")
                };
                let mut chars = text.chars().peekable();
                let mut part = "";
                loop {
                    let segment: String = chars.by_ref().take(240).collect();
                    let more = chars.peek().is_some();
                    let suffix = if more { "" } else { ending };
                    append(format!("{tag} {left:>4} {right:>4}  {part}{segment}  {suffix}"));
                    if !more { break; }
                    part = "↳ ";
                }
            }
        }
    }
    if !page.is_empty() { pages.push(page); }
    (format!("{removed} lines removed · {added} added · two lines of context"),pages)
}

// Bound the sequence comparison for large and minified files. Show the entire
// changed interval on each side instead of dropping lines or truncating text.
fn range_pages(before: &str, after: &str) -> (String,Vec<String>) {
    let start: usize = before.chars().zip(after.chars()).take_while(|(a,b)|a==b)
        .map(|(c,_)|c.len_utf8()).sum();
    let end: usize = before[start..].chars().rev().zip(after[start..].chars().rev())
        .take_while(|(a,b)|a==b).map(|(c,_)|c.len_utf8()).sum();
    let left = &before[start..before.len()-end];
    let right = &after[start..after.len()-end];
    let mut pages = Vec::new();
    let (mut l, mut r) = (0,0);
    while l < left.len() || r < right.len() {
        let mut page = String::new();
        for (sign,side,text,offset) in [
            ("−","Draft",left,&mut l),
            ("+","Version",right,&mut r),
        ] {
            if *offset == text.len() { continue; }
            let mut next = (*offset + 2048).min(text.len());
            while !text.is_char_boundary(next) { next -= 1; }
            if !page.is_empty() { page.push('\n'); }
            let segment = &text[*offset..next];
            page.push_str(&format!("{sign} {side} · bytes {}–{} · {segment:?}", start+*offset+1, start+next));
            *offset = next;
        }
        pages.push(page);
    }
    (format!("Changed interval · {} draft bytes and {} version bytes. Line breaks and special characters are escaped.",left.len(),right.len()),pages)
}

pub(super) fn compare(
    p: &Value, current: &[u8], chosen: &[u8], deadline: Instant,
) -> Result<Value,HostError> {
    let path = p["file"].as_str().filter(|name|sites_bundle::editable_path(name)).ok_or(HostError::Rejected)?;
    let before = source(current,p["draftHash"].as_str().ok_or(HostError::Rejected)?,path,deadline)?;
    let after = source(chosen,p["versionHash"].as_str().ok_or(HostError::Rejected)?,path,deadline)?;
    if before == after { return Err(HostError::Stale); }
    let (left,right) = (before.as_deref().unwrap_or_default(),after.as_deref().unwrap_or_default());
    let (summary,pages) = if left == right {
        let label = if before.is_none() { "Add an empty file" } else { "Remove an empty file" };
        (label.to_owned(),vec!["The file has no text.".to_owned()])
    } else if [left,right].iter().all(|s|s.len() <= 256*1024
        && s.bytes().filter(|&b|matches!(b,b'\n' | b'\r')).take(2049).count() <= 2048
        && s.lines().all(|line|line.len() <= 2048)) {
        lines(left,right)
    } else {
        range_pages(left,right)
    };
    Ok(json!({"file":path, "review":p["review"],"summary":summary,"pages":pages}))
}
