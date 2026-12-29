//! Prepare a single, verified working file for the editor. The desktop owns
//! the final foreground and selection check. No inspection launches an app.
use super::super::{
    navigation, project_documents, OrdinaryProfile, OrdinarySavedReports, Result,
    SavedReportContent, SavedReportPage, SavedReportRequest, SavedReportView, Stale, Unsupported,
};
use super::{app_command, checked, code_programs, SavedProjectLauncher};
use crate::ordinary_profile::native::{
    check_directory, check_regular, file_identity, normalized_path, nt_open_shared, validated_parts,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Instant,
};

pub struct PreparedCodeFile {
    _source: SavedProjectLauncher,
    _held: Vec<File>,
    program: Option<PathBuf>,
    path: String,
    line: Option<usize>,
    deadline: Instant,
}

fn working_path(folder: &str, relative: &str) -> Result<String> {
    // Split first. Never let a project-supplied component replace the root,
    // address a stream, or request a workspace or extension install.
    if relative.len() > 4096 || relative.contains(['\\', ':'])
        || relative.chars().any(|c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || relative.split('/').any(navigation::source_excluded)
        || relative.rsplit('.').next().is_some_and(|ext| ["code-workspace","vsix","lnk","url"].iter().any(|v| ext.eq_ignore_ascii_case(v)))
    {
        return Err(Unsupported);
    }
    let path = format!(r"{folder}\{}", relative.replace('/', "\\"));
    validated_parts(Path::new(&path))?;
    Ok(path)
}

fn first_change(before: &str, after: &str) -> Option<usize> {
    if before == after {
        return None;
    }
    let mut old = before.split_inclusive('\n');
    let mut last = 1;
    for (i, line) in after.split_inclusive('\n').enumerate() {
        last = i + 1;
        if old.next() != Some(line) {
            return Some(last);
        }
    }
    // A deletion at EOF has no line on the right. Land on the last real line.
    Some(last)
}

fn code_command(program: &Path, path: &str, line: Option<usize>) -> Option<Command> {
    let mut command = app_command(program)?;
    if let Some(line) = line {
        command.arg("--goto").arg(format!("{path}:{line}"));
    } else {
        command.arg(path);
    }
    Some(command)
}

impl SavedProjectLauncher {
    pub fn prepare_code_file(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        folder: &str,
        request: &SavedReportRequest,
        deadline: Instant,
    ) -> Result<PreparedCodeFile> {
        let SavedReportRequest::File {
            run,
            revision,
            path,
            ..
        } = request
        else {
            return Err(Stale);
        };
        let source = Self::inspect(profile.clone(), project, deadline)?;
        if source.root != folder {
            return Err(Stale);
        }
        let absolute = working_path(&source.root, path)?;
        // Re-read the same saved run under the current chat. In particular,
        // Never scrape the rendered gutter for a line number or trust an old
        // selection when the owner or snapshot has since changed.
        let request = SavedReportRequest::File {
            run: run.clone(),
            revision: revision.clone(),
            path: path.clone(),
            view: SavedReportView::Changes,
            page: 0,
        };
        let SavedReportPage::File {
            item,
            after_hash: Some(expected),
            content,
            ..
        } = OrdinarySavedReports::read(profile, project, task, &request, deadline)?
        else {
            return Err(Stale);
        };
        if item.path != *path
            || item.binary
            || item.status == "deleted"
            || item.review_block.is_some()
        {
            return Err(Stale);
        }
        let line = match content {
            SavedReportContent::Comparison { before, after } => first_change(&before, &after),
            _ => None,
        };
        let mut held = vec![navigation::project_document_root(
            &source.roots,
            &source.workspace,
        )?];
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let leaf = parts.peek().is_none();
            let mut entry =
                nt_open_shared(Some(held.last().ok_or(Stale)?), part, false, leaf, Some(1))?;
            if leaf {
                check_regular(&entry, file_identity(&entry)?)?;
                if normalized_path(&entry, 0)?.strip_prefix(r"\\?\") != Some(absolute.as_str())
                    || entry.metadata().map_err(|_| Stale)?.len() > 8 * 1024 * 1024
                {
                    return Err(Stale);
                }
                let mut digest = Sha256::new();
                let mut buf = [0_u8; 32768];
                loop {
                    if Instant::now() >= deadline {
                        return Err(Stale);
                    }
                    let n = entry.read(&mut buf).map_err(|_| Stale)?;
                    if n == 0 {
                        break;
                    }
                    digest.update(&buf[..n]);
                }
                if format!("{:x}", digest.finalize()) != expected {
                    return Err(Stale);
                }
            } else {
                check_directory(&entry)?;
            }
            held.push(entry);
        }
        let program = code_programs().find_map(|program| {
            let files = checked(&program)?;
            held.extend(files);
            Some(program)
        });
        let (id, active) =
            project_documents::selected_location(&source.roots, project, task, deadline)?;
        if id != source.db || active != source.root {
            return Err(Stale);
        }
        source.check_folder(deadline)?;
        Ok(PreparedCodeFile {
            _source: source,
            _held: held,
            program,
            path: absolute,
            line,
            deadline,
        })
    }
}

impl PreparedCodeFile {
    pub fn file(&self) -> &str {
        &self.path
    }
    pub fn line(&self) -> Option<usize> {
        self.line
    }
    pub fn editor_available(&self) -> bool {
        self.program.is_some()
    }
    pub fn launch(self, foreground: impl FnOnce() -> bool) -> bool {
        let Some(program) = self.program.as_deref() else {
            return false;
        };
        let Some(mut command) = code_command(program, &self.path, self.line) else {
            return false;
        };
        Instant::now() < self.deadline && foreground() && command.spawn().is_ok()
    }
}

#[cfg(test)]
mod review_editor_tests {
    use super::*;
    #[test]
    fn review_editor_accepts_plain_project_text_only() {
        let root = r"C:\Demo Project";
        assert_eq!(
            working_path(root, "src/工具 & helpers.rs").unwrap(),
            r"C:\Demo Project\src\工具 & helpers.rs"
        );
        for value in [
            "",
            "/x",
            "a//b",
            "a/./b",
            "../x",
            "a/../b",
            "a/.. /b",
            r"C:\other",
            r"\\host\p",
            "file:stream",
            "file?name",
            "x/con.txt",
            "a/\u{202e}b",
            ".git/config",
            "src/.env.local",
            "addon.VSIX",
            "demo.code-workspace",
            "shortcut.lnk",
        ] {
            assert!(working_path(root, value).is_err(), "{value}");
        }
    }
    #[test]
    fn review_editor_first_change_is_a_real_working_copy_line() {
        for (before, after, expected) in [
            ("", "new\n", Some(1)),
            ("same", "same", None),
            ("a\r\nb\r\n", "a\r\nβ\r\n", Some(2)),
            ("a\nb\nc\n", "a\nc\n", Some(2)),
            ("a\nb\n", "a\n", Some(1)),
            ("a\n", "", Some(1)),
        ] {
            assert_eq!(first_change(before, after), expected);
        }
    }
    #[test]
    fn review_editor_only_passes_one_absolute_filename_to_the_known_program() {
        let program = Path::new(r"C:\Program Files\Microsoft VS Code\Code.exe");
        let file = r"C:\My repo\x & y.rs";
        let command = code_command(program, file, Some(95)).unwrap();
        assert_eq!(command.get_current_dir(), program.parent());
        assert_eq!(command.get_program(), program.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--goto", r"C:\My repo\x & y.rs:95"]
        );
        let fallback = code_command(program, file, None).unwrap();
        assert_eq!(fallback.get_args().collect::<Vec<_>>(), [file]);
    }
}
