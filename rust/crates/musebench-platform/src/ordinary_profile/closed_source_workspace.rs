//! One immutable, bounded read for every call in an authorized workspace job.
//! Only source ranges and symbol metadata leave the process. The ordinary
//! viewer owns the file exclusions, held-directory walk and source identity.
use super::*;
use musebench_core::workspace_mcp::{Job, Operation, Query as Request};
use serde_json::{json, Value};

type Answer<T> = std::result::Result<T, &'static str>;
const UNAVAILABLE: &str = "SEMANTIC_UNAVAILABLE";
const STALE_SOURCE: &str = "SEMANTIC_STALE";
const PATH: &str = "SEMANTIC_PATH";
const POSITION: &str = "SEMANTIC_POSITION";
const ENGINE: &str = "rust-tree-sitter-local-bindings-v1";

struct Snapshot<'a> {
    files: Vec<(Arc<Source>, String)>,
    index: links::Index,
    partial: bool,
    digest: String,
    scope: Value,
    cancel: &'a AtomicBool,
    deadline: Instant,
}

fn current(cancel: &AtomicBool, deadline: Instant) -> Answer<()> {
    if cancel.load(MemoryOrder::Acquire) || Instant::now() >= deadline {
        Err(UNAVAILABLE)
    } else {
        Ok(())
    }
}

fn point(path: &str, line: usize, column: usize, len: usize) -> Value {
    json!({"path":path,"line":line,"column":column,"endLine":line,"endColumn":column+len})
}

fn name_at(text: &str, line: u32, column: u32, deadline: Instant) -> Answer<String> {
    let mut start = 0usize;
    let row = text
        .split_inclusive('\n')
        .nth(line.checked_sub(1).ok_or(POSITION)? as usize)
        .ok_or(POSITION)?;
    // Offsets come from a slice of the original immutable UTF-8 snapshot.
    let base = (row.as_ptr() as usize) - (text.as_ptr() as usize);
    let mut remaining = column.checked_sub(1).ok_or(POSITION)? as usize;
    for ch in row.trim_end_matches(['\r', '\n']).chars() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.checked_sub(ch.len_utf16()).ok_or(POSITION)?;
        start += ch.len_utf8();
    }
    if remaining != 0 {
        return Err(POSITION);
    }
    let cursor = base + start;
    let mut name = None;
    identifiers::walk(text, None, deadline, &mut |a, b, _, declaration| {
        if a > cursor {
            return false;
        }
        if declaration.is_some() && (a..b).contains(&cursor) {
            let symbol = &text[a..b];
            let before = text[..a].trim_end();
            let value = if let Some(receiver) = before
                .strip_suffix("?.")
                .or_else(|| before.strip_suffix('.'))
            {
                let receiver = receiver.trim_end();
                let id = receiver
                    .rsplit(|c: char| !identifier(c))
                    .next()
                    .unwrap_or_default();
                if id.is_empty()
                    || receiver[..receiver.len() - id.len()]
                        .trim_end()
                        .ends_with('.')
                {
                    return false;
                }
                format!("{id}.{symbol}")
            } else {
                symbol.to_string()
            };
            if value.encode_utf16().count() <= 100 {
                name = Some(value)
            }
            return false;
        }
        true
    });
    name.ok_or(POSITION)
}

impl Snapshot<'_> {
    fn run(&self, q: &Request) -> Answer<Value> {
        let started = Instant::now();
        let mut items = Vec::new();
        let mut hover = Value::Null;
        let mut truncated = self.partial;
        let mut value = json!({"operation":q.operation().name(),"snapshot":self.digest,
            "scope":self.scope,"engine":ENGINE});
        let file = |name: &str| self.files.iter().find(|(s, _)| s.path == name).ok_or(PATH);
        match q {
            Request::Position {
                operation,
                path,
                line,
                column,
            } => {
                let (source, text) = file(path)?;
                let name = name_at(text, *line, *column, self.deadline)?;
                let lookup = match operation {
                    Operation::Hover => links::Lookup::Info,
                    Operation::Implementation => links::Lookup::Implementations,
                    Operation::Definition | Operation::References => links::Lookup::Links,
                    _ => return Err(UNAVAILABLE),
                };
                value["path"] = json!(path);
                value["line"] = json!(line);
                value["column"] = json!(column);
                let mut page = ProjectSourcePage::default();
                self.index
                    .finish(
                        path,
                        &source.hash,
                        &name,
                        &mut page,
                        self.cancel,
                        self.deadline,
                        lookup,
                    )
                    .map_err(|_| UNAVAILABLE)?;
                truncated |= page.truncated || page.link_note.is_some();
                for hit in &page.hits {
                    let declaration = matches!(&hit.linked, Some(("Declaration", _)));
                    let mut loc = point(&hit.path, hit.line, hit.column, hit.length);
                    match operation {
                        Operation::Hover => {
                            if let Some((signature, docs)) = &page.quick_info {
                                loc["display"] = json!(signature);
                                loc["documentation"] = json!(docs.as_deref().unwrap_or(""));
                                hover = loc;
                                break;
                            }
                        }
                        Operation::Definition if !declaration => continue,
                        Operation::References if declaration => continue,
                        _ => items.push(loc),
                    }
                }
            }
            _ => {
                let mut filter = None;
                let mut path_only = None;
                let diagnostics = matches!(q, Request::SyntaxDiagnostics { .. });
                match q {
                    Request::WorkspaceSymbols { query } => {
                        value["query"] = json!(query);
                        filter = Some(query.to_lowercase());
                    }
                    Request::DocumentSymbols { path } | Request::SyntaxDiagnostics { path } => {
                        file(path)?;
                        path_only = Some(path.as_str());
                        value["path"] = json!(path);
                        if diagnostics {
                            value["diagnosticKind"] = json!("syntax");
                        }
                    }
                    _ => return Err(UNAVAILABLE),
                }
                for (source, text) in &self.files {
                    if path_only.is_some_and(|p| p != source.path) {
                        continue;
                    }
                    current(self.cancel, self.deadline)?;
                    let (entries, more) = syntax::read(
                        &source.path,
                        text,
                        diagnostics,
                        filter.as_deref(),
                        MAX_RESULTS - items.len(),
                        self.cancel,
                        self.deadline,
                    )
                    .ok_or(UNAVAILABLE)?;
                    truncated |= more;
                    for entry in entries {
                        let prefix = text.get(..entry.start).ok_or(UNAVAILABLE)?;
                        let token = text.get(entry.start..entry.end).ok_or(UNAVAILABLE)?;
                        let line = prefix.bytes().filter(|&c| c == b'\n').count() + 1;
                        let column = prefix
                            .rsplit('\n')
                            .next()
                            .ok_or(UNAVAILABLE)?
                            .encode_utf16()
                            .count()
                            + 1;
                        let mut loc =
                            point(&source.path, line, column, token.encode_utf16().count());
                        if let Some(message) = entry.message {
                            loc["message"] = json!(message);
                            loc["category"] = json!("error");
                            loc["code"] = json!("TREE_SITTER_SYNTAX");
                        } else {
                            loc["kind"] = json!(entry.label);
                            loc["name"] = json!(token);
                        }
                        items.push(loc);
                    }
                    if more {
                        break;
                    }
                }
            }
        }
        current(self.cancel, self.deadline)?;
        value["items"] = Value::Array(items);
        value["hover"] = hover;
        value["truncated"] = json!(truncated);
        value["elapsedMs"] = json!(started.elapsed().as_millis() as u64);
        Ok(value)
    }
}

impl OrdinarySourceRoots {
    pub(crate) fn workspace_analysis(
        &self,
        project: &str,
        task: &str,
        root: &str,
        job: &Job,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Answer<Value> {
        let started = Instant::now();
        let deadline = deadline.min(started + Duration::from_secs(15));
        if self.work_controller.is_some()
            || job.calls.is_empty()
            || job.calls.len() > 8
            || (!job.batch && job.calls.len() != 1)
        {
            return Err(UNAVAILABLE);
        }
        current(cancel, deadline)?;
        let owner = OrdinaryProjectDocuments::hold(self.profile.clone(), project, task, deadline)
            .map_err(|_| STALE_SOURCE)?;
        if owner.location != root {
            return Err(STALE_SOURCE);
        }
        let directory = &owner.ancestry.first().ok_or(STALE_SOURCE)?.file;
        let id = file_identity(directory).map_err(|_| STALE_SOURCE)?;
        let _permit = Permit::enter(id).map_err(|_| UNAVAILABLE)?;
        let mut scan = Scan {
            owner: &owner,
            root: id,
            query: Query {
                mode: ProjectSourceMode::ScriptIdentifier,
                needle: String::new(),
                case_sensitive: true,
            },
            path_filter: String::new(),
            deadline: deadline.min(started + Duration::from_secs(5)),
            cancelled: cancel,
            entries: 0,
            finished: false,
            page: ProjectSourcePage::default(),
            links: None,
            capture: Some(Vec::new()),
        };
        scan.walk(directory, "", &mut Vec::new())
            .map_err(|_| STALE_SOURCE)?;
        current(cancel, deadline)?;
        let files = scan.capture.take().ok_or(UNAVAILABLE)?;
        let mut index = links::Index::new(links::Lookup::Implementations);
        let mut digest = Sha256::new();
        let mut partial = scan.page.truncated;
        let mut bytes = 0usize;
        let navigation = job
            .calls
            .iter()
            .any(|c| matches!(&c.query, Request::Position { .. }));
        for (source, text) in &files {
            current(cancel, deadline)?;
            let path = &source.path;
            digest.update(
                format!("{}:{path}:{}:", path.encode_utf16().count(), text.len()).as_bytes(),
            );
            digest.update(text.as_bytes());
            bytes += text.len();
            if navigation && !index.add(source.clone(), text, deadline) {
                partial = true
            }
        }
        let scope = json!({"files":files.len(),"bytes":bytes,"entries":scan.entries,
            "skipped":{"excludedOrUnreadable":scan.page.skipped},"config":"fixed-no-project-config",
            "standardLibrary":false,"bounded":true,"truncated":partial});
        let snapshot = Snapshot {
            files,
            index,
            partial,
            digest: format!("{:x}", digest.finalize()),
            scope,
            cancel,
            deadline,
        };
        let result = if job.batch {
            let mut calls = Vec::new();
            let mut remaining = 120 * 1024usize;
            for call in &job.calls {
                current(cancel, deadline)?;
                let mut row = json!({"id":call.id,"operation":call.query.operation().name()});
                match snapshot.run(&call.query) {
                    Ok(answer) => {
                        let size = serde_json::to_vec(&answer).map_err(|_| UNAVAILABLE)?.len();
                        if size > remaining {
                            return Err("SEMANTIC_LIMIT");
                        }
                        remaining -= size;
                        row["status"] = json!("completed");
                        row["result"] = answer;
                    }
                    Err(reason) => {
                        row["status"] = json!("failed");
                        row["error"] = json!(reason);
                    }
                }
                calls.push(row);
            }
            json!({"kind":"workspace-batch","version":1,"calls":calls,"snapshot":snapshot.digest,
              "scope":snapshot.scope,"engine":ENGINE,"elapsedMs":started.elapsed().as_millis() as u64})
        } else {
            snapshot.run(&job.calls[0].query)?
        };
        current(cancel, deadline)?;
        owner.verify(deadline).map_err(|_| STALE_SOURCE)?;
        if file_identity(directory).map_err(|_| STALE_SOURCE)? != id {
            return Err(STALE_SOURCE);
        }
        if serde_json::to_vec(&result).map_err(|_| UNAVAILABLE)?.len() > 128 * 1024 {
            return Err("SEMANTIC_LIMIT");
        }
        Ok(result)
    }
}
