use super::*;

struct Link {
    title: String,
    path: String,
}
fn decode_uri(value: &str) -> Option<String> {
    let mut input = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(b) = input.next() {
        if b == b'%' {
            let hi = char::from(input.next()?).to_digit(16)?;
            let lo = char::from(input.next()?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
fn local(value: &str, root: &str) -> Option<String> {
    let href =
        value.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    let url;
    let mut value = href;
    if href.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:")) {
        // A drive-letter path can cause the URL parser to discard the
        // original file host. Check that authority before normalization.
        let raw = &href[5..];
        if raw.contains('\\') || raw.chars().any(char::is_control) {
            return None;
        }
        if let Some(tail) = raw.strip_prefix("//") {
            let host = tail.split(['/', '?', '#']).next()?;
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            if tail.starts_with("//") {
                return None;
            }
        }
        url = url::Url::parse(href).ok()?;
        if url
            .host_str()
            .is_some_and(|h| !h.is_empty() && h != "localhost")
        {
            return None;
        }
        value = url.path();
        if value.as_bytes().get(0) == Some(&b'/')
            && value.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
            && value.as_bytes().get(2..4) == Some(b":/")
        {
            value = &value[1..];
        }
    }
    let candidate = decode_uri(value.split(['?', '#']).next()?)?.replace('\\', "/");
    let base = root.replace('\\', "/");
    let base = base.trim_end_matches('/');
    let candidate = if !base.is_empty()
        && candidate
            .get(..base.len())
            .is_some_and(|s| s.to_lowercase() == base.to_lowercase())
        && candidate.as_bytes().get(base.len()) == Some(&b'/')
    {
        &candidate[base.len() + 1..]
    } else {
        &candidate
    };
    let path = candidate.strip_prefix("./").unwrap_or(candidate);
    if path.contains(':')
        || path.bytes().any(|b| b < 32)
        || path.split('/').any(|p| p.is_empty() || p.starts_with('.'))
    {
        return None;
    }
    let (_, ext) = path.rsplit_once('.')?;
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "html"
            | "htm"
            | "md"
            | "markdown"
            | "pdf"
            | "docx"
            | "pptx"
            | "txt"
            | "json"
            | "csv"
            | "tsv"
            | "yaml"
            | "yml"
            | "xml"
            | "tex"
            | "log"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "svg"
    ) {
        return None;
    }
    Some(path.to_owned())
}

#[cfg(test)]
mod local_link_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn file_scheme_case_is_insensitive_without_expanding_project_scope() {
        let root = r"C:\work\project";
        for href in ["file:///C:/work/project/report%20one.pdf", "FILE:///C:/work/project/report%20one.pdf", "FiLe:///C:/work/project/report%20one.pdf"] {
            assert_eq!(local(href, root).as_deref(), Some("report one.pdf"));
        }
        assert!(local("FILE://elsewhere/C:/work/project/report.pdf", root).is_none());
        assert!(local("file:////elsewhere/C:/work/project/report.pdf", root).is_none());
        assert!(local(r"file:\\elsewhere\C:\work\project\report.pdf", root).is_none());
        assert_eq!(local("File://LOCALHOST/C:/work/project/report.pdf", root).as_deref(), Some("report.pdf"));
        assert!(local("FILE:///C:/work/project/../other.pdf", root).is_none());
        let found = links("[Report](FILE:///C:/work/project/report%20one.pdf)", root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "report one.pdf");
    }
}
fn links(text: &str, root: &str) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    musebench_core::document_links::visit(text, |label, href| {
        if let Some(path) = local(href, root) {
            if !found.iter().any(|row| row.path == path) {
                let label = label.trim();
                let title = if label.is_empty()
                    || label.contains(['/', '\\', ':'])
                    || label.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    }) {
                    path.rsplit('/').next().unwrap_or("Document")
                } else {
                    label
                };
                found.push(Link {
                    title: title.to_owned(),
                    path,
                });
            }
        }
        found.len() < 20
    });
    found
}
pub(super) fn selected_root(
    db: &Connection,
    task: &str,
    project: Option<&str>,
) -> Result<Option<String>, ReadError> {
    Ok(db.query_row("SELECT json_extract(p.json,'$.root') FROM app a JOIN tasks t ON t.id=?1
        JOIN projects p ON p.id=json_extract(t.json,'$.projectId') WHERE a.id=1
        AND json_extract(a.json,'$.task.id')=?1 AND json_extract(a.json,'$.task.projectId')=p.id
        AND json_extract(a.json,'$.activeProject.id')=p.id AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
        AND (?2 IS NULL OR p.id=?2) AND length(json_extract(p.json,'$.root')) BETWEEN 1 AND 4096",
        params![task,project], |r| r.get(0)).optional()?)
}
// Old history can outlive the original task's bounded in-memory message list.
pub(super) fn matches_retained(m: &StoredMessage, saved: Option<&Option<Value>>) -> bool {
    saved.is_none_or(|item| matching_body(m, item.as_ref()).is_some())
}

pub(super) fn rows(text: &str, root: &str) -> Vec<Value> {
    let links = links(text, root);
    links
        .iter()
        .enumerate()
        .filter(|(_, link)| {
            crate::ordinary_profile::OrdinaryProjectDocuments::supports_link(&link.path)
        })
        .map(|(index, link)| {
            let repeated = links
                .iter()
                .any(|other| other.path != link.path && other.title == link.title);
            let title = if repeated {
                let basename = link.path.rsplit('/').next().unwrap_or(&link.path);
                format!("{} ({} · link {})", link.title, basename, index + 1)
            } else {
                link.title.clone()
            };
            json!({"index":index,"title":title})
        })
        .collect()
}
impl OrdinarySourceRoots {
    pub(in crate::ordinary_profile) fn read_existing_task_snapshot<T>(&self,task:&str,deadline:Instant,read:impl FnOnce(&Connection)->T)->Result<Option<T>,ProfileError>{
        self.read_bootstrap_task_db(task,deadline,|db|Ok(read(db)))
    }
    pub(crate) fn reviewed_message_link(
        &self,
        project: &str,
        task: &str,
        root: &str,
        message: &str,
        revision: &str,
        index: usize,
        deadline: Instant,
    ) -> Result<Option<String>, ProfileError> {
        if index >= 20 || message.is_empty() || message.len() > 800 || revision.len() != 64 {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_task_db(task, deadline, |db| {
            valid_member(db, task)?;
            if selected_root(db, task, Some(project))?.as_deref() != Some(root) {
                return Err(ReadError::Stale);
            }
            let mut statement = db.prepare(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=?"
            ))?;
            let mut records = statement.query(params![task, message])?;
            let row = records.next()?.ok_or(ReadError::Stale)?;
            let mut budget = 5 * 1024 * 1024;
            let m = stored_message_for_history(row, &mut budget, true)?;
            if m.revision != revision
                || !matches_retained(&m, task_messages(db, task)?.get(message))
            {
                return Err(ReadError::Stale);
            }
            links(m.text.split('\0').next().unwrap_or(""), root)
                .into_iter()
                .nth(index)
                .map(|l| l.path)
                .ok_or(ReadError::Stale)
        })
    }
}
