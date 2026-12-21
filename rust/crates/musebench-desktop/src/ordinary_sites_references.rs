//! Read the verified local bundle once per review. A save regenerates the
//! entire plan before using any selected row. No UI-supplied source or offset
//! is accepted, and the existing bundle writer still owns the transaction.
use super::*;

#[path = "ordinary_sites_local_links.rs"]
mod links;

impl LocalSitesActor {
    // Return the original spelling so the editor can select an exact match.
    pub(crate) fn reference_first(source: &str, query: &str) -> Option<usize> {
        let mut first = None;
        scan_percent_matches(source, query, |at| { first = Some(at); false }).ok()?;
        first
    }

    pub(crate) fn verifies_folder_link(source:&str, relocated_source:&str, before:&str, after:&str, old:&str, new:&str)->bool {
        sites_bundle::editable_path(source) && sites_bundle::editable_path(relocated_source)
            && sites_bundle::admits_entry(old,false) && sites_bundle::admits_entry(new,false)
            && links::resolve(source,before).as_deref()==Some(old)
            && links::resolve(relocated_source,after).as_deref()==Some(new)
    }

    // The UI verifies both halves of every proposed relative URL against
    // the specific binary move it will show, including sibling CSS URLs.
    pub(crate) fn verifies_asset_link(
        source: &str, before: &str, after: &str, old: &str, new: &str,
    ) -> bool {
        sites_bundle::editable_path(source)
            && links::resolve(source, before).as_deref() == Some(old)
            && links::resolve(source, after).as_deref() == Some(new)
    }
}

// Case-fold only the two hex digits of valid percent escapes. The rest of
// the query remains case-sensitive and no URL decoding or rewriting occurs.
// Bound candidate comparisons so adversarial repetitive files fail closed.
fn scan_percent_matches(source: &str, query: &str, mut hit: impl FnMut(usize) -> bool) -> Result<(), ()> {
    if query.is_empty() { return Err(()); }
    let q = query.as_bytes();
    let mut folded = vec![false; q.len()];
    let mut i = 0;
    while i + 2 < q.len() {
        if q[i] == b'%' && q[i + 1].is_ascii_hexdigit() && q[i + 2].is_ascii_hexdigit() {
            folded[i + 1] = true; folded[i + 2] = true; i += 3;
        } else { i += 1; }
    }
    if !folded.iter().any(|v| *v) {
        for (at, _) in source.match_indices(query) { if !hit(at) { break; } }
        return Ok(());
    }
    let first = query.chars().next().ok_or(())?;
    let mut cursor = 0;
    let mut budget = 16 * 1024 * 1024usize;
    while let Some(relative) = source[cursor..].find(first) {
        let at = cursor + relative;
        budget = budget.checked_sub(q.len()).ok_or(())?;
        let candidate = source.as_bytes().get(at..at.saturating_add(q.len()));
        let matches = candidate.is_some_and(|bytes| bytes.iter().zip(q).enumerate().all(|(i, (&a, &b))|
            if folded[i] { a.eq_ignore_ascii_case(&b) } else { a == b }));
        if matches {
            if !hit(at) { return Ok(()); }
            cursor = at + q.len();
        } else { cursor = at + first.len_utf8(); }
    }
    Ok(())
}

#[::core::prelude::v1::test]
fn encoded_reference_search_folds_only_escape_hex_digits() {
    let source = "Caf%c3%A9/ Caf%C3%a9/ caf%C3%A9/";
    let mut matches = Vec::new();
    scan_percent_matches(source, "Caf%C3%A9", |at| { matches.push(at); true }).unwrap();
    assert_eq!(matches, vec![0, 11]);
    assert_eq!(LocalSitesActor::reference_first(source, "Caf%C3%A9"), Some(0));
    assert_eq!(LocalSitesActor::reference_first(source, "caf%c3%a9"), Some(22));
    assert_eq!(LocalSitesActor::reference_first("%GG", "%gg"), None);
    assert_eq!(LocalSitesActor::reference_first("about/", "About"), None);
}

// Both the literal matches and the link parser yield ascending UTF-8
// offsets. Avoid repeatedly scanning a large source prefix for every hit.
fn locations(source: &str) -> impl FnMut(usize) -> (usize,usize) + '_ {
    let (mut start, mut line, mut column) = (0usize,1usize,1usize);
    move |at: usize| {
        for ch in source[start..at].chars() {
            if ch == '\n' { line += 1; column = 1; }
            else { column += 1; }
        }
        start = at;
        (line,column)
    }
}

fn sample(source: &str, at: usize, query: &str, (line,column): (usize,usize)) -> Value {
    let left = source[..at].char_indices().rev().take(48)
        .take_while(|(_,c)| !matches!(*c,'\r'|'\n')).last().map_or(at,|(i,_)|i);
    let suffix = &source[at+query.len()..];
    let right = suffix.chars().take_while(|c| !matches!(*c,'\r'|'\n')).take(64).collect::<String>();
    json!({"line":line,"column":column,"context":format!("{}{query}{right}", &source[left..at])})
}

pub(super) struct MovePlan<'a> {
    pub(super) targets: &'a std::collections::BTreeMap<String,String>,
    pub(super) rows: Value,
    pub(super) folder: bool,
}

pub(super) fn review(
    files: &mut [(String,Vec<u8>)], p: &Value, file: &str, destination: &str,
    action: &str, moves: Option<&MovePlan<'_>>, deadline: Instant,
) -> Result<Value,HostError> {
    let moving_folder = moves.and_then(|_| file.rsplit_once('/').map(|(folder, _)| folder));
    let query = if action == "search" { destination }
        else { moving_folder.unwrap_or(file).rsplit('/').next().ok_or(HostError::Rejected)? };
    if query.is_empty() { return Err(HostError::Rejected); }
    let rename = action == "rename";
    if rename {
        let target = destination.to_lowercase();
        for (path,_) in files.iter().filter(|(path,_)|path.as_str() != file) {
            let name = path.to_lowercase();
            if name == target || name.strip_prefix(target.as_str()).is_some_and(|s|s.starts_with('/'))
                || target.strip_prefix(name.as_str()).is_some_and(|s|s.starts_with('/'))
            {
                return Err(HostError::Rejected);
            }
        }
    }
    files.sort_by(|a,b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    // Review the moved source first, independently of old-name search hits.
    // Resolve references against the pre-move inventory, including binary
    // assets. Only editable sources can receive changes below.
    if rename && sites_bundle::editable_path(file) {
        let index = files.iter().position(|(path,_)|path == file).ok_or(HostError::Stale)?;
        files[..=index].rotate_right(1);
    }
    let paths = files.iter().map(|(path,_)|path.as_str()).collect::<std::collections::BTreeSet<_>>();
    let mut rows = Vec::new();
    let mut plans = Vec::new();
    let mut scanned = 0;
    let mut preview_budget = 512 * 1024;
    for (index,(path,bytes)) in files.iter().enumerate() {
        if Instant::now() >= deadline { return Err(HostError::Rejected); }
        if !sites_bundle::editable_path(path) { continue; }
        scanned += 1;
        let raw = std::str::from_utf8(bytes).map_err(|_| HostError::Rejected)?;
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let bom = raw.len()-text.len();
        let mut count = 0usize;
        let mut samples = Vec::new();
        let mut location = locations(text);
        if action == "search" {
            scan_percent_matches(text, query, |at| {
                if count < 8 { samples.push(sample(text,at,&text[at..at+query.len()],location(at))); }
                count += 1;
                true
            }).map_err(|_| HostError::Rejected)?;
        } else {
            for (at,_) in text.match_indices(query) {
                if count < 8 { samples.push(sample(text,at,query,location(at))); }
                count += 1;
            }
        }
        // A stylesheet sitting beside a moved asset can refer to just its
        // basename. Parse every source in one pass for a folder operation,
        // independently of literal matches for the old directory name.
        if count == 0 && !rename && moves.is_none() { continue; }
        let proposed = if rename || moves.is_some() {
            if let Some(plan)=moves.filter(|plan|plan.folder) {
                links::find_folder(text,path,file,destination,&paths,plan.targets)
            } else {links::find(text,path,file,destination,&paths,moves.map(|plan|plan.targets))}
        } else { Some(Vec::new()) };
        let mut manual = proposed.is_none();
        let mut edits = proposed.unwrap_or_default();
        let cost = edits.iter().map(|edit| edit.range.len() + edit.link.len() + edit.target.len() + 160).sum::<usize>();
        if cost > preview_budget {
            manual = true;
            edits.clear();
        } else {
            preview_budget -= cost;
        }
        // Unsupported local syntax may name the renamed item even without a
        // literal match, including in sources outside the renamed directory.
        let manual_move_or_rename = manual && (rename || moves.is_some());
        if count == 0 && !(rename && path == file) && edits.is_empty()
            && !manual_move_or_rename {
            continue;
        }
        let mut changes = Vec::new();
        let mut location = locations(text);
        for edit in &mut edits {
            let (line,column) = location(edit.range.start);
            changes.push(json!({"line":line,"column":column,"offset":edit.range.start,
                "before":&text[edit.range.clone()],"after":edit.link,"target":edit.target}));
            edit.range.start += bom;
            edit.range.end += bom;
        }
        rows.push(json!({"path":path,"count":count,"samples":samples,"changes":changes,"manual":manual}));
        plans.push((index,edits));
    }
    drop(paths);
    if Instant::now() >= deadline { return Err(HostError::Rejected); }
    let mut report = json!({"id":p["id"],"revision":p["revision"],"draftHash":p["draftHash"],
        "action":action,"file":file,"destination":destination,"query":query,"scanned":scanned,"files":rows});
    if let Some(plan) = moves { report["moves"] = plan.rows.clone(); }
    let asset = p.get("asset");
    let proof = match asset {
        Some(info) => serde_json::to_vec(&(&report, info)),
        None => serde_json::to_vec(&report),
    }.map_err(|_|HostError::Rejected)?;
    let digest = format!("{:x}",Sha256::digest(proof));
    report["digest"] = json!(digest);
    if p["operation"] == "sourceReferences" { return Ok(report); }
    if report["digest"] != p["digest"] { return Err(HostError::Stale); }
    let selected = p["selected"].as_array().ok_or(HostError::Rejected)?;
    if selected.is_empty() && (asset.is_some() && (rename || action == "remove" || moves.is_some())
        || moves.is_some_and(|plan|plan.folder)) {
        return Ok(report);
    }
    if (!rename && moves.is_none()) || selected.is_empty() || selected.len() > plans.len() { return Err(HostError::Rejected); }
    let mut previous = None;
    let mut replacements = Vec::with_capacity(selected.len());
    for row in selected {
        let key = row.as_u64().and_then(|k|usize::try_from(k).ok()).ok_or(HostError::Rejected)?;
        if previous.is_some_and(|n| key <= n) || Instant::now() >= deadline { return Err(HostError::Rejected); }
        previous = Some(key);
        let (index,edits) = plans.get(key).ok_or(HostError::Rejected)?;
        if edits.is_empty() { return Err(HostError::Rejected); }
        let bytes = &files[*index].1;
        let mut projected = bytes.len();
        for edit in edits {
            projected = projected.checked_sub(edit.range.len()).and_then(|n| n.checked_add(edit.link.len()))
                .ok_or(HostError::Rejected)?;
        }
        if projected > 5 * 1024 * 1024 { return Err(HostError::Rejected); }
        let mut next = Vec::with_capacity(projected);
        let mut cursor = 0;
        for edit in edits {
            next.extend_from_slice(bytes.get(cursor..edit.range.start).ok_or(HostError::Rejected)?);
            next.extend_from_slice(edit.link.as_bytes());
            cursor = edit.range.end;
        }
        next.extend_from_slice(bytes.get(cursor..).ok_or(HostError::Rejected)?);
        replacements.push((*index, next));
    }
    for (index, next) in replacements { files[index].1 = next; }
    Ok(report)
}

#[cfg(test)]
mod encoded_repair_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn invalid_later_selection_leaves_all_sources_unchanged() {
        let mut files = vec![("a.html".into(), b"<img src='old.png'>".to_vec()),
            ("b.html".into(), b"<img src='old.png'>".to_vec()), ("old.png".into(), vec![1])];
        let mut request = json!({"operation":"sourceReferences","action":"rename","id":"site",
            "revision":"rev","draftHash":"hash","file":"old.png","destination":"new.png"});
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let report = review(&mut files, &request, "old.png", "new.png", "rename", None, deadline).unwrap();
        let before = files.clone();
        request["operation"] = json!("changeSource");
        request["digest"] = report["digest"].clone();
        request["selected"] = json!([0, 2]);
        assert!(review(&mut files, &request, "old.png", "new.png", "rename", None, deadline).is_err());
        assert_eq!(files, before);
    }
    #[::core::prelude::v1::test]
    fn rename_keeps_unsupported_external_reference_without_literal_match() {
        let original = b"<img src='assets/%2Fbad.png'>".to_vec();
        let mut files = vec![("index.html".into(), original.clone()),
            ("assets/photo.png".into(), vec![1])];
        let request = json!({"operation":"sourceReferences","action":"rename","id":"site",
            "revision":"rev","draftHash":"hash","file":"assets/photo.png",
            "destination":"assets/new.png"});
        let report = review(&mut files, &request, "assets/photo.png", "assets/new.png", "rename", None,
            Instant::now() + std::time::Duration::from_secs(5)).unwrap();
        let row = report["files"].as_array().unwrap().iter()
            .find(|row| row["path"] == "index.html").unwrap();
        assert_eq!(row["count"], 0);
        assert_eq!(row["manual"], true);
        assert!(row["changes"].as_array().unwrap().is_empty());
        assert_eq!(files.iter().find(|(path,_)| path == "index.html").unwrap().1, original);
    }
    #[::core::prelude::v1::test]
    fn folder_review_rebases_moved_and_external_sources_under_one_digest() {
        let mut files=vec![("index.html".into(),b"<a href='pages/css/main.css?x#y'>css</a>".to_vec()),
            ("pages/home.html".into(),b"<title>Home</title>".to_vec()),
            ("pages/css/main.css".into(),b"a{background:url(../../global.png)}".to_vec()),
            ("global.png".into(),vec![1])];
        let plan=folder_moves::Plan::new(&files,"pages/home.html","site/docs").unwrap();
        let view=MovePlan{targets:&plan.targets,rows:json!(&plan.rows),folder:true};
        let mut request=json!({"operation":"sourceReferences","action":"moveFolder","id":"site",
            "revision":"rev","draftHash":"hash","file":"pages/home.html","destination":"site/docs"});
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        let report=review(&mut files,&request,"pages/home.html","site/docs","moveFolder",Some(&view),deadline).unwrap();
        let rows=report["files"].as_array().unwrap();
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0]["path"],"index.html");
        assert_eq!(rows[0]["changes"][0]["after"],"site/docs/css/main.css");
        assert_eq!(rows[1]["path"],"pages/css/main.css");
        assert_eq!(rows[1]["changes"][0]["after"],"../../../global.png");
        request["operation"]=json!("changeSource");request["digest"]=report["digest"].clone();
        request["selected"]=json!([]);
        let mut unchanged=files.clone();
        review(&mut unchanged,&request,"pages/home.html","site/docs","moveFolder",Some(&view),deadline).unwrap();
        assert_eq!(unchanged,files);
        let mut stale=request.clone();stale["digest"]=json!("wrong");
        assert!(review(&mut unchanged,&stale,"pages/home.html","site/docs","moveFolder",Some(&view),deadline).is_err());
        request["selected"]=json!([0,1]);
        review(&mut files,&request,"pages/home.html","site/docs","moveFolder",Some(&view),deadline).unwrap();
        drop(view);plan.apply(&mut files).unwrap();
        assert_eq!(files.iter().find(|(p,_)|p=="index.html").unwrap().1,b"<a href='site/docs/css/main.css?x#y'>css</a>");
        assert_eq!(files.iter().find(|(p,_)|p=="site/docs/css/main.css").unwrap().1,b"a{background:url(../../../global.png)}");
        assert!(files.iter().any(|(p,_)|p=="site/docs/home.html"));
    }

    #[::core::prelude::v1::test]
    fn folder_review_keeps_ambiguous_outside_sources_without_literal_matches() {
        let mut files=vec![("index.html".into(),b"<a href='p%61ges/%2Fbad'>unknown</a>".to_vec()),
            ("pages/home.html".into(),b"<title>Home</title>".to_vec())];
        let plan=folder_moves::Plan::new(&files,"pages/home.html","docs").unwrap();
        let view=MovePlan{targets:&plan.targets,rows:json!(&plan.rows),folder:true};
        let request=json!({"operation":"sourceReferences","action":"moveFolder","id":"site",
            "revision":"rev","draftHash":"hash","file":"pages/home.html","destination":"docs"});
        let report=review(&mut files,&request,"pages/home.html","docs","moveFolder",Some(&view),
            Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        let row=&report["files"][0];
        assert_eq!(row["path"],"index.html");assert_eq!(row["count"],0);
        assert_eq!(row["manual"],true);assert!(row["changes"].as_array().unwrap().is_empty());
    }

    #[::core::prelude::v1::test]
    fn asset_move_keeps_manual_encoded_only_rows_and_applies_only_reviewed_edits() {
        let manual = b"<img src='ass%65ts/%2Fbad.png'>".to_vec();
        let valid = b"<img src='assets/Caf%C3%A9.png?x#y'>".to_vec();
        let mut files = vec![("a.html".into(), manual.clone()), ("b.html".into(), valid),
            ("assets/Café.png".into(), vec![1])];
        let targets = std::collections::BTreeMap::from([("assets/Café.png".into(), "new/Café.png".into())]);
        let plan = MovePlan { targets: &targets, rows: json!([]), folder: false };
        let mut request = json!({"operation":"sourceReferences","action":"moveAssets","id":"site",
            "revision":"rev","draftHash":"hash","file":"assets/Café.png","destination":"new"});
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let report = review(&mut files, &request, "assets/Café.png", "new", "moveAssets", Some(&plan), deadline).unwrap();
        let rows = report["files"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "a.html");
        assert_eq!(rows[0]["count"], 0);
        assert_eq!(rows[0]["manual"], true);
        assert!(rows[0]["changes"].as_array().unwrap().is_empty());
        assert_eq!(rows[1]["path"], "b.html");
        assert_eq!(rows[1]["changes"][0]["after"], "new/Caf%C3%A9.png");
        request["operation"] = json!("changeSource");
        request["digest"] = report["digest"].clone();
        request["selected"] = json!([0]);
        let before = files.clone();
        assert!(review(&mut files, &request, "assets/Café.png", "new", "moveAssets", Some(&plan), deadline).is_err());
        assert_eq!(files, before);
        request["selected"] = json!([1]);
        review(&mut files, &request, "assets/Café.png", "new", "moveAssets", Some(&plan), deadline).unwrap();
        assert_eq!(files.iter().find(|(path,_)| path == "a.html").unwrap().1, manual);
        assert_eq!(files.iter().find(|(path,_)| path == "b.html").unwrap().1,
            b"<img src='new/Caf%C3%A9.png?x#y'>");
    }

    #[::core::prelude::v1::test]
    fn folder_review_keeps_ambiguous_moved_and_unmoved_sources_without_matches() {
        let mut files = vec![
            ("index.html".into(), b"<a href='p%61ges/%2Fbad'>outside</a>".to_vec()),
            ("pages/home.html".into(), b"<a href='%2Fbad'>inside</a>".to_vec()),
        ];
        let plan = folder_moves::Plan::new(&files, "pages/home.html", "docs").unwrap();
        let view = MovePlan { targets: &plan.targets, rows: json!(&plan.rows), folder: true };
        let request = json!({"operation":"sourceReferences","action":"moveFolder","id":"site",
            "revision":"rev","draftHash":"hash","file":"pages/home.html","destination":"docs"});
        let report = review(&mut files, &request, "pages/home.html", "docs", "moveFolder", Some(&view),
            Instant::now() + std::time::Duration::from_secs(5)).unwrap();
        let rows = report["files"].as_array().unwrap();
        for path in ["index.html", "pages/home.html"] {
            let row = rows.iter().find(|row| row["path"] == path).unwrap();
            assert_eq!(row["count"], 0);
            assert_eq!(row["manual"], true);
            assert!(row["changes"].as_array().unwrap().is_empty());
        }
    }

    #[::core::prelude::v1::test]
    fn ambiguous_nested_index_is_reported_without_a_literal_filename_match() {
        let mut files=vec![("guide/index.html".into(),b"<img src='Caf%C3%A9.png'>".to_vec()),
            ("guide/Café.png".into(),vec![1]),("Café.png".into(),vec![2])];
        let request=json!({"operation":"sourceReferences","action":"rename", "id":"site",
            "revision":"rev","draftHash":"hash","file":"guide/Café.png", "destination":"guide/new.png"});
        let report=review(&mut files,&request,"guide/Café.png","guide/new.png","rename",None,
            Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        let rows=report["files"].as_array().unwrap();
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0]["path"],"guide/index.html");
        assert_eq!(rows[0]["count"],0);
        assert_eq!(rows[0]["manual"],true);
        assert!(rows[0]["changes"].as_array().unwrap().is_empty());
    }

    #[::core::prelude::v1::test]
    fn index_alias_renames_are_reviewed_even_without_index_filename_matches() {
        let mut files=vec![("index.html".into(),b"<a href='guide/?x#y'>Guide</a>".to_vec()),
            ("guide/index.html".into(),b"<title>Guide</title>".to_vec())];
        let request=json!({"operation":"sourceReferences","action":"rename", "id":"site",
            "revision":"rev","draftHash":"hash","file":"guide/index.html", "destination":"guide/new.html"});
        let report=review(&mut files,&request,"guide/index.html","guide/new.html","rename",None,
            Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        let rows=report["files"].as_array().unwrap();
        assert_eq!(rows.len(),2);
        assert_eq!(rows[1]["path"],"index.html");
        assert_eq!(rows[1]["count"],0);
        assert_eq!(rows[1]["changes"][0]["before"],"guide/");
        assert_eq!(rows[1]["changes"][0]["after"],"guide/new.html");
    }

    #[::core::prelude::v1::test]
    fn encoded_only_references_are_reviewed_and_unselected_files_stay_unchanged() {
        let source=b"<img src=\"assets/Caf%c3%a9.png?v=1#top\">".to_vec();
        let mut files=vec![("a.html".into(),source.clone()),("b.html".into(),source.clone()),
            ("assets/Café.png".into(),vec![1])];
        let mut request=json!({"operation":"sourceReferences","action":"rename",
            "id":"site","revision":"rev","draftHash":"hash","file":"assets/Café.png",
            "destination":"assets/new.png"});
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        let report=review(&mut files,&request,"assets/Café.png","assets/new.png","rename",None,deadline).unwrap();
        let rows=report["files"].as_array().unwrap();
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0]["count"],0);
        assert_eq!(rows[0]["changes"].as_array().unwrap().len(),1);
        request["operation"]=json!("changeSource");
        request["digest"]=report["digest"].clone();
        request["selected"]=json!([0]);
        review(&mut files,&request,"assets/Café.png","assets/new.png","rename",None,deadline).unwrap();
        assert_eq!(files.iter().find(|(p,_)|p=="a.html").unwrap().1,b"<img src=\"assets/new.png?v=1#top\">");
        assert_eq!(files.iter().find(|(p,_)|p=="b.html").unwrap().1,source);
    }
}
