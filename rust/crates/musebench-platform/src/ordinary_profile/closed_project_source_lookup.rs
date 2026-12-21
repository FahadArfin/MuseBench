// Local, lexical lookup. The viewer opens only a hit issued under its own
// project root, re-authenticated against the held directory chain and bytes.
use super::*;
use std::{
    io::{Read, Seek},
    sync::{Mutex, atomic::{AtomicBool, Ordering as MemoryOrder}},
    time::Duration,
};

const MAX_FILES: usize = 500;
const FILE_BYTES: usize = 256 * 1024;
const TOTAL_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESULTS: usize = 100;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectSourceMode { Literal, WholeWord, Definition, ScriptIdentifier, ScriptDeclaration, ScriptSymbols, ScriptOutline, ScriptDiagnostics, ScriptLinks }
#[path = "closed_source_syntax.rs"]
mod syntax;
#[path="closed_source_workspace.rs"]
mod workspace;
impl ProjectSourceMode {
    pub fn document(self) -> bool { matches!(self, Self::ScriptOutline | Self::ScriptDiagnostics) }
    pub fn script(self)->bool { matches!(self, Self::ScriptIdentifier | Self::ScriptDeclaration | Self::ScriptSymbols | Self::ScriptOutline | Self::ScriptDiagnostics | Self::ScriptLinks) }
}
#[path = "closed_source_identifiers.rs"]
mod identifiers;
#[path = "closed_source_links.rs"]
mod links;

#[derive(Clone, Default)]
pub struct ProjectSourcePage {
    pub hits: Vec<ProjectSourceHit>,
    pub document_summary: Vec<(String,Option<usize>)>,
    pub link_note: Option<&'static str>,
    pub quick_info: Option<(String, Option<String>)>,
    /// Local syntax hint only. Never sent to the CLI as an explicit annotation.
    pub initializer_shape: Option<String>,
    pub scanned_files: usize,
    pub scanned_bytes: usize,
    pub skipped: usize,
    pub truncated: bool,
}
#[derive(Clone)]
pub struct ProjectSourceHit {
    pub path: String,
    pub hash: String,
    /// One-based line and UTF-16 column in the displayed text, without BOM.
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub preview: String,
    pub definition: bool,
    pub linked: Option<(&'static str, String)>,
    source: Arc<Source>,
    position: (usize, usize, usize),
}

struct Source {
    task: String,
    project: String,
    database: Identity,
    root: Identity,
    folders: Vec<Identity>,
    stamp: Fingerprint,
    path: String,
    hash: String,
}

include!("closed_project_source_terms.rs");

struct Permit(Identity);
static ACTIVE: Mutex<Vec<Identity>> = Mutex::new(Vec::new());
impl Permit {
    fn enter(id: Identity) -> Result<Self> {
        let mut active = ACTIVE.lock().map_err(|_| Unsupported)?;
        if active.len() >= 2 || active.contains(&id) { return Err(Unsupported); }
        active.push(id);
        Ok(Self(id))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() { active.retain(|id| *id != self.0); }
    }
}

fn eligible_part(name: &str) -> bool {
    if !eligible_name(name) || navigation::source_excluded(name) { return false; }
    let lower = name.to_ascii_lowercase();
    !matches!(lower.as_str(), "artifacts" | "cache" | "tmp" | "temp" | "logs" |
        "keys" | "auth.json" | "local.settings.json" | "kubeconfig" | "certificates")
        && !lower.starts_with("service-account") && !lower.starts_with("service_account")
        && !["id_rsa", "id_ed25519", "id_dsa", "id_ecdsa"].iter().any(|prefix| lower.starts_with(*prefix))
        && !lower.split(['.', '_', '-']).any(|part|
            matches!(part, "env" | "credential" | "credentials" | "secret" | "secrets" | "passwd" |
                "password" | "passwords" | "apikey" | "token" | "tokens" | "privatekey" | "keychain" | "keystore"))
}

fn source_kind(name: &str) -> Option<Language> {
    use crate::services::DocumentPreviewKind;
    let (_, ext) = name.rsplit_once('.')?;
    if !matches!(crate::services::document_preview_kind(ext),
        Some(DocumentPreviewKind::Text | DocumentPreviewKind::Markdown)) { return None; }
    match ext.to_ascii_lowercase().as_str() {
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx" => Some(Language::Script),
        "rs" => Some(Language::Rust),
        "css" => Some(Language::Css),
        "md" | "markdown" | "tex" | "txt" => Some(Language::Text),
        "json" | "xml" | "yaml" | "yml" => Some(Language::Data),
        _ => None,
    }
}

fn captured_bytes(file: &mut File, stamp: Fingerprint, deadline: Instant, cancel: &AtomicBool) -> Result<Vec<u8>> {
    if stamp.size > FILE_BYTES as u64 { return Err(Unsupported); }
    check_regular(file, stamp.id)?;
    let mut bytes = Vec::with_capacity(stamp.size as usize);
    let mut buffer = [0u8; 32 * 1024];
    loop {
        if cancel.load(MemoryOrder::Acquire) || Instant::now() >= deadline { return Err(Stale); }
        let length = file.read(&mut buffer).map_err(|_| Stale)?;
        if length == 0 { break; }
        if bytes.len() + length > stamp.size as usize { return Err(Stale); }
        bytes.extend_from_slice(&buffer[..length]);
    }
    if bytes.len() != stamp.size as usize || !stamp.same(Fingerprint::read(file)?, false) {
        return Err(Stale);
    }
    file.rewind().map_err(|_| Stale)?;
    check_regular(file, stamp.id)?;
    Ok(bytes)
}

struct Scan<'a> {
    owner: &'a OrdinaryProjectDocuments,
    root: Identity,
    query: Query,
    path_filter: String,
    deadline: Instant,
    cancelled: &'a AtomicBool,
    entries: usize,
    finished: bool,
    page: ProjectSourcePage,
    links: Option<links::Index>,
    capture: Option<Vec<(Arc<Source>, String)>>,
}
impl Scan<'_> {
    fn stop(&mut self) -> Result<bool> {
        if self.cancelled.load(MemoryOrder::Acquire) { return Err(Stale); }
        if self.finished || Instant::now() >= self.deadline {
            self.finished = true;
            self.page.truncated = true;
        }
        Ok(self.finished)
    }

    fn walk(&mut self, directory: &File, prefix: &str, parents: &mut Vec<Identity>) -> Result<()> {
        if self.stop()? { return Ok(()); }
        let path = normalized_path(directory, 1)?;
        let entries = match std::fs::read_dir(path) {
            Ok(rows) => rows,
            Err(_) if parents.is_empty() => return Err(Unsupported),
            Err(_) => { self.page.skipped += 1; return Ok(()); }
        };
        let mut names = Vec::new();
        for entry in entries {
            if self.stop()? { return Ok(()); }
            if self.entries == MAX_ENTRIES {
                self.page.truncated = true;
                break;
            }
            self.entries += 1;
            let Ok(entry) = entry else { self.page.skipped += 1; continue; };
            let Ok(name) = entry.file_name().into_string() else { self.page.skipped += 1; continue; };
            if !eligible_part(&name) || prefix.encode_utf16().count() + name.encode_utf16().count() > 1000 {
                self.page.skipped += 1;
                continue;
            }
            let Ok(kind) = entry.file_type() else { self.page.skipped += 1; continue; };
            let lower = name.to_ascii_lowercase();
            let priority = if kind.is_dir() {
                if parents.len() >= MAX_DEPTH || self.entries >= MAX_ENTRIES {
                    self.page.skipped += 1;
                    self.page.truncated = true;
                    continue;
                }
                if self.query.mode.document()
                    && !self.page.document_summary.iter().any(|(path,_)|path.starts_with(&format!("{prefix}{name}/"))) { continue; }
                match lower.as_str() {
                    "src" => 0,
                    "crates" | "rust" | "lib" | "app" | "packages" => 1,
                    "docs" | "tests" | "test" | "examples" => 4,
                    _ => 2,
                }
            } else if kind.is_file() {
                if self.query.mode.document() && !self.page.document_summary.iter().any(|(path,_)|*path == format!("{prefix}{name}")) { continue; }
                if (!self.query.mode.document() && !self.path_filter.is_empty() && !format!("{prefix}{name}").to_lowercase().contains(&self.path_filter))
                    || self.query.mode.script() && !matches!(source_kind(&name),Some(Language::Script)) {
                    continue;
                }
                match source_kind(&name) {
                    Some(Language::Script | Language::Rust) => 0,
                    Some(Language::Css) => 3,
                    Some(_) if self.query.mode != ProjectSourceMode::Definition => 5,
                    _ => continue,
                }
            } else {
                self.page.skipped += 1;
                continue;
            };
            names.push((priority, lower, name, kind.is_dir()));
        }
        names.sort_unstable();
        for (_, _, name, is_dir) in names {
            if self.stop()? { break; }
            if self.page.scanned_files >= MAX_FILES || self.page.scanned_bytes >= TOTAL_BYTES {
                self.finished = true;
                self.page.truncated = true;
                break;
            }
            if is_dir && self.entries >= MAX_ENTRIES {
                self.page.truncated = true;
                self.page.skipped += 1;
                continue;
            }
            let Ok(child) = open_child(directory, &name, is_dir) else { self.page.skipped += 1; continue; };
            let relative = format!("{prefix}{name}");
            if is_dir {
                parents.push(file_identity(&child)?);
                self.walk(&child, &format!("{relative}/"), parents)?;
                parents.pop();
            } else {
                self.file(child, relative, parents)?;
            }
        }
        Ok(())
    }

    fn file(&mut self, mut file: File, path: String, parents: &[Identity]) -> Result<()> {
        let language = source_kind(&path).ok_or(Unsupported)?;
        let stamp = Fingerprint::read(&file)?;
        if stamp.size > FILE_BYTES.min(TOTAL_BYTES - self.page.scanned_bytes) as u64 {
            self.page.skipped += 1;
            self.page.truncated = true;
            return Ok(());
        }
        self.page.scanned_files += 1;
        self.page.scanned_bytes += stamp.size as usize;
        let bytes = match captured_bytes(&mut file, stamp, self.deadline, self.cancelled) {
            Ok(bytes) => bytes,
            Err(_) if self.cancelled.load(MemoryOrder::Acquire) => return Err(Stale),
            Err(_) => { self.page.skipped += 1; self.page.truncated = true; return Ok(()); }
        };
        let Ok(text) = std::str::from_utf8(&bytes) else { self.page.skipped += 1; return Ok(()); };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if protected_content(text) { self.page.skipped += 1; return Ok(()); }
        if let Some(files)=self.capture.as_mut() {
            files.push((Arc::new(Source {
                project:self.owner.project.clone(),task:self.owner.task.clone(),
                database:self.owner.db_id,root:self.root,folders:parents.to_vec(),
                stamp,path,hash:format!("{:x}",Sha256::digest(&bytes)),
            }),text.to_owned()));
            return Ok(());
        }
        if let Some(index) = self.links.as_mut() {
            let proof = Arc::new(Source {
                project: self.owner.project.clone(), task: self.owner.task.clone(),
                database: self.owner.db_id, root: self.root, folders: parents.to_vec(),
                stamp, path, hash: format!("{:x}", Sha256::digest(&bytes)),
            });
            if !index.add(proof, text, self.deadline) {
                self.page.skipped += 1;
                self.page.truncated = true;
            }
            return Ok(());
        }
        let symbols=self.query.mode==ProjectSourceMode::ScriptSymbols;
        if self.query.mode.document() || symbols {
            let diagnostics = self.query.mode == ProjectSourceMode::ScriptDiagnostics;
            let available=MAX_RESULTS.saturating_sub(self.page.hits.len());
            let needle=symbols.then_some(self.query.needle.as_str());
            let Some((entries, truncated)) = syntax::read(&path,text,diagnostics,needle,available,self.cancelled,self.deadline) else {
                if self.cancelled.load(MemoryOrder::Acquire){return Err(Stale)}
                self.page.skipped+=1;
                self.page.truncated=true;
                return Ok(())
            };
            if !symbols && !truncated {
                let (_,count)=self.page.document_summary.iter_mut().find(|(name,_)|name==&path).ok_or(Stale)?;
                *count=Some(entries.len());
            }
            if symbols && truncated {self.finished=true;}
            self.page.truncated |= truncated;
            if entries.is_empty() {
                if self.page.document_summary.len() != 1 || truncated {return Ok(())}
                self.page.link_note = Some(if diagnostics { "No syntax errors detected by Tree-sitter" }
                    else { "No named declarations in this file" });
                return Ok(());
            }
            let source=Arc::new(Source {
                project: self.owner.project.clone(), task: self.owner.task.clone(),
                database: self.owner.db_id, root: self.root, folders: parents.to_vec(),
                stamp, path: path.clone(), hash: format!("{:x}", Sha256::digest(&bytes)),
            });
            for entry in entries {
                if self.cancelled.load(MemoryOrder::Acquire) || Instant::now() >= self.deadline {return Err(Stale)}
                let prefix = text.get(..entry.start).ok_or(Unsupported)?;
                let name = text.get(entry.start..entry.end).ok_or(Unsupported)?;
                let line = prefix.bytes().filter(|&b|b==b'\n').count()+1;
                let start = prefix.rsplit('\n').next().ok_or(Unsupported)?;
                let column = start.encode_utf16().count()+1;
                let length = name.encode_utf16().count();
                let line_text = text[entry.start-start.len()..].split('\n').next().ok_or(Unsupported)?;
                let context = excerpt(line_text,start.len(),start.len()+name.len());
                self.page.hits.push(ProjectSourceHit {
                    path:path.clone(), hash:source.hash.clone(), line,column,length,
                    preview:entry.message.map_or_else(||context.clone(),|message|format!("{message} · {context}")),
                    definition:!diagnostics,linked:Some((entry.label,name.to_owned())),
                    source:source.clone(), position:(line,column,length),
                });
            }
            return Ok(());
        }
        // Tokenize the whole script once so comments, quoted strings and
        // template literals can span lines. Reuse the same file identities,
        // protected-content exclusions and verified open path as text hits.
        let script=self.query.mode.script();
        let mut ranges=Vec::new();
        if script {
            let limit=MAX_RESULTS-self.page.hits.len();
            let scanned=identifiers::visit(text,&self.query.needle,self.deadline,&mut |start,end,definition|{
                if self.cancelled.load(MemoryOrder::Acquire){return false;}
                if definition || self.query.mode!=ProjectSourceMode::ScriptDeclaration {
                    ranges.push((start,end,definition));
                }
                ranges.len()<=limit
            });
            if self.cancelled.load(MemoryOrder::Acquire){return Err(Stale);}
            if !scanned {self.page.truncated=true;}
            if ranges.is_empty(){return Ok(());}
        }
        let mut ranges=ranges.into_iter().peekable();
        let mut offset=0;
        let mut lexer = Lex::new(language);
        let mut proof: Option<Arc<Source>> = None;
        for (line_number, raw) in text.split('\n').enumerate() {
            if line_number % 64 == 0 && self.stop()? { break; }
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let mut matches = Vec::new();
            if script {
                while let Some((start,end,definition))=ranges.next_if(|(s,_,_)| *s<offset+raw.len()) {
                    let a=start.checked_sub(offset).ok_or(Unsupported)?;
                    let b=end.checked_sub(offset).ok_or(Unsupported)?;
                    let token = line.get(a..b).ok_or(Unsupported)?;
                    if token != self.query.needle {return Err(Unsupported);}
                    matches.push((a,b,definition));
                }
                offset+=raw.len()+1;
            } else {
                let declarations = lexer.declarations(line);
                let available = MAX_RESULTS - self.page.hits.len();
                self.query.visit(line, &declarations, |start, end, definition| {
                    matches.push((start, end, definition));
                    matches.len() <= available
                });
            }
            for (start, end, definition) in matches {
                if self.page.hits.len() == MAX_RESULTS {
                    self.page.truncated = true;
                    self.finished = true;
                    return Ok(());
                }
                let source = proof.get_or_insert_with(|| Arc::new(Source {
                    project: self.owner.project.clone(), task: self.owner.task.clone(),
                    database: self.owner.db_id, root: self.root, folders: parents.to_vec(),
                    stamp, path: path.clone(), hash: format!("{:x}", Sha256::digest(&bytes)),
                }));
                let line_number = line_number + 1;
                let column = line[..start].encode_utf16().count() + 1;
                let length = line[start..end].encode_utf16().count();
                self.page.hits.push(ProjectSourceHit {
                    path: path.clone(), hash: source.hash.clone(), line: line_number,
                    column, length, preview: excerpt(line, start, end), definition, linked: None,
                    source: source.clone(), position: (line_number, column, length),
                });
            }
        }
        Ok(())
    }
}

impl OrdinaryProjectDocuments {
    /// No subprocess, project configuration or plugin is loaded for a lookup.
    /// A cancellation never returns partial results to a different owner.
    pub fn search_sources(
        &self, query: &str, mode: ProjectSourceMode, case_sensitive: bool,
        cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        self.search_sources_in(query,mode,case_sensitive,"",cancelled,deadline)
    }

    pub fn search_sources_in(
        &self, query: &str, mode: ProjectSourceMode, case_sensitive: bool, filter:&str,
        cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        if mode == ProjectSourceMode::ScriptLinks { return Err(Unsupported); }
        self.scan_sources(query, mode, case_sensitive, filter, None, cancelled, deadline)
    }

    pub fn linked_sources(&self, query: &str, path: &str, hash: &str,
        cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        self.scan_sources(query, ProjectSourceMode::ScriptLinks, true, "", Some((path,hash,links::Lookup::Links)), cancelled, deadline)
    }

    pub fn linked_source_info(&self, query: &str, path: &str, hash: &str,
        cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        self.scan_sources(query, ProjectSourceMode::ScriptLinks, true, "", Some((path,hash,links::Lookup::Info)), cancelled, deadline)
    }

    pub fn linked_implementations(&self, query: &str, path: &str, hash: &str,
        cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        self.scan_sources(query, ProjectSourceMode::ScriptLinks, true, "",
            Some((path,hash,links::Lookup::Implementations)), cancelled, deadline)
    }

    fn scan_sources(
        &self, query: &str, mode: ProjectSourceMode, case_sensitive: bool, filter:&str,
        origin: Option<(&str, &str, links::Lookup)>, cancelled: &AtomicBool, deadline: Instant,
    ) -> Result<ProjectSourcePage> {
        if filter.encode_utf16().count()>160 || filter.chars().any(char::is_control){return Err(Unsupported);}
        let path_filter=filter.trim().replace('\\',"/").to_lowercase();
        let deadline = deadline.min(Instant::now() + Duration::from_secs(5));
        // The separator cannot occur in Windows file names. Select exact
        // names in one guarded walk, never open paths from the query.
        let mut page=ProjectSourcePage::default();
        if mode.document() {
            if !filter.is_empty() || query.encode_utf16().count()>1000 { return Err(Unsupported); }
            for item in query.split('|') {
                let path=item.trim().replace('\\',"/");
                if page.document_summary.len()==8 || path.contains(':') || path.chars().any(char::is_control)
                    || path.split('/').any(|part| part.is_empty() || part=="." || part==".." || !eligible_part(part))
                    || !matches!(source_kind(&path),Some(Language::Script))
                    || page.document_summary.iter().any(|(name,_)|name==&path) {return Err(Unsupported)}
                page.document_summary.push((path,None));
            }
        }
        let query = if mode.document() {
            Query { needle: String::new(), mode, case_sensitive: true }
        } else if mode == ProjectSourceMode::ScriptSymbols {
            if query.encode_utf16().count()>100 || query.chars().any(char::is_control) {return Err(Unsupported)}
            Query {needle:query.trim().to_lowercase(), mode, case_sensitive:false}
        } else if mode == ProjectSourceMode::ScriptLinks && query.contains('.') {
            if query.encode_utf16().take(101).count() > 100 { return Err(Unsupported); }
            let (object, member) = query.split_once('.').ok_or(Unsupported)?;
            let mut qualified = Query::new(object, mode, true)?;
            let member = Query::new(member, mode, true)?;
            qualified.needle.push('.');
            qualified.needle.push_str(&member.needle);
            qualified
        } else {
            Query::new(query, mode, case_sensitive || mode.script())?
        };
        if cancelled.load(MemoryOrder::Acquire) || Instant::now() >= deadline { return Err(Stale); }
        let root = &self.ancestry.first().ok_or(Stale)?.file;
        let id = file_identity(root)?;
        let _permit = Permit::enter(id)?;
        self.verify(deadline)?;
        let mut scan = Scan {
            owner: self, root: id, query, path_filter, cancelled, entries: 0, finished: false,
            // Reserve time for the final selected-task and root verification.
            deadline: deadline.checked_sub(Duration::from_millis(250)).ok_or(Unsupported)?,
            page,
            capture: None,
            links: origin.map(|(_, _, lookup)| links::Index::new(lookup)),
        };
        scan.walk(root, "", &mut Vec::new())?;
        if mode.document() {
            let order=&scan.page.document_summary;
            scan.page.hits.sort_by_key(|hit|order.iter().position(|(name,_)|name==&hit.path));
            if order.iter().any(|(_,n)|n.is_none()) {scan.page.truncated=true;}
        }
        if mode==ProjectSourceMode::ScriptSymbols {
            let needle=&scan.query.needle;
            scan.page.hits.sort_by_cached_key(|hit|hit.linked.as_ref().map(|(_,name)|syntax::rank(name,needle)));
        }
        if let (Some(index), Some((path,hash,lookup))) = (&scan.links, origin) {
            index.finish(path, hash, &scan.query.needle, &mut scan.page, cancelled, scan.deadline, lookup)?;
        }
        self.verify(deadline)?;
        if cancelled.load(MemoryOrder::Acquire) || file_identity(root)? != id { return Err(Stale); }
        Ok(scan.page)
    }

    pub fn open_source_hit(&self, hit: &ProjectSourceHit, deadline: Instant) -> Result<(Self, File)> {
        let source = &hit.source;
        if source.project != self.project || source.task != self.task || source.database != self.db_id
            || source.root != file_identity(&self.ancestry.first().ok_or(Stale)?.file)?
            || hit.path != source.path || hit.hash != source.hash
            || hit.position != (hit.line, hit.column, hit.length)
        {
            return Err(Stale);
        }
        self.verify(deadline)?;
        let mut owner = Self::hold(self.roots.profile.clone(), &self.project, &self.task, deadline)?;
        if owner.db_id != self.db_id || owner.location != self.location
            || file_identity(&owner.ancestry[0].file)? != source.root { return Err(Stale); }
        let mut parts = source.path.split('/');
        let name = parts.next_back().ok_or(Stale)?;
        if !eligible_part(name) || source_kind(name).is_none() || parts.clone().count() != source.folders.len() {
            return Err(Stale);
        }
        for (part, id) in parts.zip(&source.folders) {
            if Instant::now() >= deadline || !eligible_part(part) { return Err(Stale); }
            let file = open_child(&owner.ancestry.last().ok_or(Stale)?.file, part, true)?;
            if file_identity(&file)? != *id { return Err(Stale); }
            owner.ancestry.push(Folder { name: part.to_owned(), file });
        }
        let mut file = open_child(&owner.ancestry.last().ok_or(Stale)?.file, name, false)?;
        if !source.stamp.same(Fingerprint::read(&file)?, false) { return Err(Stale); }
        let bytes = captured_bytes(&mut file, source.stamp, deadline, &AtomicBool::new(false))?;
        if format!("{:x}", Sha256::digest(&bytes)) != source.hash { return Err(Stale); }
        owner.entries.push(Entry {
            row: ProjectDocumentRow { name: name.to_owned(), directory: false },
            stamp: source.stamp,
        });
        owner.verify(deadline)?;
        Ok((owner, file))
    }
}
