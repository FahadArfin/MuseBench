//! Snapshot-only analysis. Retain locations, never extra copies of instruction text.
use std::collections::HashMap;

const EXAMPLE_LIMIT: usize = 8;
pub(super) const MIN_CHARS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub file: usize,
    pub line: usize,
}

#[derive(Default)]
pub(super) struct Audit {
    pub markdown_files: usize,
    pub repeated: usize,
    pub examples: Vec<(Location, Location)>,
    pub origins: Vec<Origin>,
    pub root_guides: usize,
    pub duplicates: usize,
    pub source_duplicates: usize,
}

// Names describe the reviewed snapshot only. Never infer a provider, active
// rule, import graph or trust priority from a filename.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Origin {
    kind: &'static str,
    same_as: Option<usize>,
    same_source_as: Option<usize>,
}

impl Origin {
    pub(super) fn label(&self) -> String {
        match self.same_source_as.or(self.same_as) {
            Some(first) => format!("{} · Same decoded text as file {first}", self.kind),
            None => self.kind.to_owned(),
        }
    }
}

const ROOT_GUIDE: &str = "Project root guide";

fn origin(name: &str) -> &'static str {
    let path = name.to_ascii_lowercase();
    if matches!(
        path.as_str(),
        "agents.md" | "muse.md" | "claude.md" | "codex.md"
    ) {
        return ROOT_GUIDE;
    }
    if path == ".muse/settings.json" {
        return "Project settings";
    }
    let Some((folder, rest)) = path.split_once('/') else {
        return "Other project file";
    };
    if !matches!(folder, ".muse" | ".agents" | ".claude" | ".codex") {
        return "Other project file";
    }
    if rest.starts_with("skills/") && rest.ends_with("/skill.md") {
        "Skill definition"
    } else if rest.starts_with("rules/") && rest.ends_with(".md") {
        "Rules folder document"
    } else if rest.ends_with(".md") {
        "Project folder document"
    } else {
        "Project support file"
    }
}

pub(super) fn review_status(saved: bool, matched: bool) -> &'static str {
    match (saved, matched) {
        (_, true) => "Matched the saved review when inspected.",
        (true, false) => "Saved review is stale. The inspected fingerprint differs.",
        (false, false) => "No saved review for this project.",
    }
}

// Count distinct strings shared by different files in second-source order.
// Compare the displayed, decoded text; preserve case, indentation and spacing.
pub(super) fn inspect(files: &[(String, String)]) -> Audit {
    let mut audit = Audit::default();
    let mut seen = HashMap::new();
    let mut documents = HashMap::new();
    let mut source_texts = HashMap::new();
    for (file, (name, text)) in files.iter().enumerate() {
        let kind = origin(name);
        if kind == ROOT_GUIDE {
            audit.root_guides += 1;
        }
        let same_source_as = if text.trim().is_empty() {
            None
        } else {
            let first = *source_texts.entry(text.as_str()).or_insert(file + 1);
            (first != file + 1).then_some(first)
        };
        if same_source_as.is_some() {
            audit.source_duplicates += 1;
        }
        audit.origins.push(Origin {
            kind,
            same_as: None,
            same_source_as,
        });
        if !name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        audit.markdown_files += 1;
        if !text.trim().is_empty() {
            let first = *documents.entry(text.as_str()).or_insert(file + 1);
            if first != file + 1 {
                audit.origins[file].same_as = Some(first);
                audit.duplicates += 1;
            }
        }
        for (index, line) in text.lines().enumerate() {
            if line.trim().chars().take(MIN_CHARS).count() < MIN_CHARS {
                continue;
            }
            let here = Location {
                file: file + 1,
                line: index + 1,
            };
            let (first, counted) = seen.entry(line).or_insert((here, false));
            if first.file != here.file && !*counted {
                *counted = true;
                audit.repeated += 1;
                if audit.examples.len() < EXAMPLE_LIMIT {
                    audit.examples.push((*first, here));
                }
            }
        }
    }
    audit
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "Check the final build before publishing.";

    #[test]
    fn instruction_origins_preserve_snapshot_order_and_distinguish_root_guides() {
        let report = inspect(&[
            (".muse/settings.json".into(), "{}".into()),
            (".agents/skills/review/SKILL.md".into(), "short".into()),
            (".claude/rules/sub/example.md".into(), "short\n".into()),
            (".codex/AGENTS.md".into(), "short".into()),
            ("AGENTS.md".into(), "short".into()),
            ("MUSE.md".into(), "short".into()),
        ]);
        assert_eq!((report.root_guides, report.duplicates), (2, 3));
        assert_eq!(report.origins[0].kind, "Project settings");
        assert_eq!(report.origins[1].kind, "Skill definition");
        assert_eq!(report.origins[2].kind, "Rules folder document");
        assert_eq!(report.origins[2].same_as, None);
        assert_eq!(report.origins[3].kind, "Project folder document");
        assert_eq!(report.origins[5].same_as, Some(2));
        assert_eq!(report.repeated, 0);
    }

    #[test]
    fn instruction_origins_exclude_blank_and_non_markdown_matches() {
        let report = inspect(&[
            ("CLAUDE.md".into(), " ".into()),
            ("CODEX.md".into(), " ".into()),
            (".agents/info.txt".into(), "text".into()),
            (".agents/info.md".into(), "text".into()),
        ]);
        assert_eq!((report.markdown_files, report.duplicates), (3, 0));
        assert_eq!(origin("../AGENTS.md"), "Other project file");
        assert_ne!(origin(".muse/rules/AGENTS.md"), ROOT_GUIDE);
    }

    #[test]
    fn distinguishes_absent_stale_and_matching_reviews() {
        assert!(review_status(false, false).contains("No saved"));
        assert!(review_status(true, false).contains("stale"));
        assert!(review_status(true, true).contains("Matched"));
    }

    #[test]
    fn reports_first_pair_once_in_source_order() {
        let a = inspect(&[
            ("AGENTS.md".into(), format!("\n{RULE}\r\n{RULE}")),
            ("settings.json".into(), RULE.into()),
            (".agents/x/SKILL.MD".into(), RULE.into()),
            ("MUSE.md".into(), RULE.into()),
        ]);
        assert_eq!((a.markdown_files, a.repeated), (3, 1));
        assert_eq!(
            a.examples,
            [(Location { file: 1, line: 2 }, Location { file: 3, line: 1 })]
        );
    }

    #[test]
    fn ignores_short_lines_and_preserves_case_spacing_and_unicode() {
        let short = "界".repeat(MIN_CHARS - 1);
        let a = inspect(&[
            ("AGENTS.md".into(), format!("{RULE}\n{RULE}\n{short}")),
            (
                "MUSE.md".into(),
                format!(" {RULE}\n{}\n{short}", RULE.to_lowercase()),
            ),
        ]);
        assert_eq!(a.repeated, 0);
        assert_eq!(inspect(&[]).markdown_files, 0);
    }

    #[test]
    fn limits_display_without_losing_total() {
        let lines = (0..20).map(|i| format!("{RULE} {i}\n")).collect::<String>();
        let a = inspect(&[("a.md".into(), lines.clone()), ("b.md".into(), lines)]);
        assert_eq!(a.repeated, 20);
        assert_eq!(a.examples.len(), EXAMPLE_LIMIT);
        assert_eq!(a.examples.last().unwrap().1.line, EXAMPLE_LIMIT);
    }
}
