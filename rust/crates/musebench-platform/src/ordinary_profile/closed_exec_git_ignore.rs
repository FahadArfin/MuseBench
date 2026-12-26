// Bounded matching against held ignore snapshots. This module never reads
// Git configuration, walks paths, accesses the filesystem or starts Git.
pub(super) struct Rule {
    scope: String,
    pattern: String,
    include: bool,
    directory: bool,
    anchored: bool,
}

impl Inventory {
    pub(super) fn rules(&mut self, bytes: &[u8]) -> Result<()> {
        self.scoped_rules(bytes, "")
    }
    pub(super) fn scoped_rules(&mut self, bytes: &[u8], scope: &str) -> Result<()> {
        let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
        // Git consumes a BOM only at the beginning of each ignore file.
        for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
            let line = trim_ignore_spaces(line);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (include, pattern) = line.strip_prefix('!').map_or((false, line), |p| (true, p));
            let anchored = pattern.starts_with('/') || pattern.trim_end_matches('/').contains('/');
            let directory = pattern.ends_with('/');
            let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
            let pattern = pattern.strip_suffix('/').unwrap_or(pattern);
            if pattern.is_empty()
                || !supported_double_star(pattern)
                || pattern.len() > 256
                || !supported_pattern(pattern)
                || self.rules.len() >= 256
            {
                return Err(Unsupported);
            }
            self.rules.push(Rule {
                scope: self.key(scope),
                pattern: self.key(pattern),
                include,
                directory,
                anchored,
            });
        }
        Ok(())
    }
    pub(super) fn decision(&self, path: &str, dir: bool) -> Option<bool> {
        self.rules
            .iter()
            .rev()
            .find(|r| {
                let relative = if r.scope.is_empty() {
                    Some(path)
                } else {
                    path.strip_prefix(&r.scope)
                        .and_then(|p| p.strip_prefix('/'))
                };
                relative.is_some_and(|path| {
                    (!r.directory || dir)
                        && matches_rule(
                            &r.pattern,
                            if r.anchored {
                                path
                            } else {
                                path.rsplit('/').next().unwrap_or(path)
                            },
                        )
                })
            })
            .map(|r| r.include)
            .or(if self.no_global { Some(true) } else { None })
    }
}

// A space preceded by an odd number of escapes is part of the name.
// Walk back only through the trailing run, never through a component.
fn trim_ignore_spaces(mut line: &str) -> &str {
    while let Some(prefix) = line.strip_suffix(' ') {
        let escapes = prefix.bytes().rev().take_while(|&b| b == b'\\').count();
        if escapes % 2 != 0 {
            break;
        }
        line = prefix;
    }
    line
}

// Permit quoted punctuation. Slashes are always component separators here.
// Reject unknown escapes instead of changing an unsupported rule's meaning.
fn quoted(p: &[u8], i: usize) -> Option<u8> {
    let byte = *p.get(i + 1)?;
    b" #![]*?\\-^".contains(&byte).then_some(byte)
}

fn class(p: &[u8], start: usize, value: u8) -> Option<(usize, bool)> {
    if p.get(start) != Some(&b'[') {
        return None;
    }
    let mut i = start + 1;
    let negate = matches!(p.get(i), Some(b'!' | b'^'));
    if negate {
        i += 1;
    }
    let mut any = false;
    let mut matched = false;
    while p.get(i).copied()? != b']' {
        let first = *p.get(i)?;
        if first == b'\\' {
            matched |= quoted(p, i)? == value;
            i += 2;
            any = true;
            continue;
        }
        if !first.is_ascii_alphanumeric() && !b" ._-()@+#!".contains(&first) {
            return None;
        }
        i += 1;
        let last = if p.get(i) == Some(&b'-') && p.get(i + 1) != Some(&b']') {
            i += 1;
            let last = *p.get(i)?;
            if !first.is_ascii_alphanumeric()
                || !last.is_ascii_alphanumeric()
                || last < first
                || first.is_ascii_lowercase() != last.is_ascii_lowercase()
                || first.is_ascii_uppercase() != last.is_ascii_uppercase()
            {
                return None;
            }
            i += 1;
            last
        } else {
            first
        };
        any = true;
        matched |= first <= value && value <= last;
    }
    any.then_some((i + 1, matched != negate))
}

fn supported_pattern(pattern: &str) -> bool {
    let p = pattern.as_bytes();
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            b'[' => {
                let Some((end, _)) = class(p, i, 0) else {
                    return false;
                };
                i = end;
            }
            b'\\' if quoted(p, i).is_some() => i += 2,
            b if b.is_ascii_alphanumeric() || b"/-._*? ()@+#!~%,=&$".contains(&b) => i += 1,
            _ => return false,
        }
    }
    true
}

fn supported_double_star(pattern: &str) -> bool {
    let parts: Vec<_> = pattern.split('/').collect();
    !parts
        .iter()
        .any(|p| p.is_empty() || (p.contains("**") && *p != "**"))
        && !parts.windows(2).any(|p| p[0] == "**" && p[1] == "**")
}

fn matches_rule(pattern: &str, path: &str) -> bool {
    // '*' and '?' match only within a path component.
    fn component(p: &[u8], s: &[u8]) -> bool {
        let (mut i, mut j, mut star, mut next) = (0, 0, None, 0);
        while j < s.len() {
            let matched_end = if i < p.len() && p[i] == b'[' {
                class(p, i, s[j]).and_then(|(end, matched)| matched.then_some(end))
            } else if p.get(i) == Some(&b'\\') {
                (quoted(p, i) == Some(s[j])).then_some(i + 2)
            } else if i < p.len() && (p[i] == b'?' || (p[i] != b'*' && p[i] == s[j])) {
                Some(i + 1)
            } else {
                None
            };
            if let Some(end) = matched_end {
                i = end;
                j += 1;
            } else if i < p.len() && p[i] == b'*' {
                star = Some(i);
                i += 1;
                next = j;
            } else if let Some(at) = star {
                next += 1;
                j = next;
                i = at + 1;
            } else {
                return false;
            }
        }
        p[i..].iter().all(|b| *b == b'*')
    }
    if !pattern.contains("**") {
        let mut parts = path.split('/');
        return pattern.split('/').all(|p| {
            parts
                .next()
                .is_some_and(|s| component(p.as_bytes(), s.as_bytes()))
        }) && parts.next().is_none();
    }
    // Walkers cap depth at 16; use stack storage for their usual paths.
    // Preserve matching semantics for deeper direct callers with a heap fallback.
    fn dynamic(pattern: &str, path: &str, previous: &mut [bool], current: &mut [bool]) -> bool {
        previous[0] = true;
        let mut patterns = pattern.split('/').peekable();
        while let Some(p) = patterns.next() {
            current.fill(false);
            if p == "**" {
                let trailing = patterns.peek().is_none();
                if !trailing {
                    current[0] = previous[0];
                }
                for j in 1..previous.len() {
                    current[j] = current[j - 1] || previous[j - 1] || (!trailing && previous[j]);
                }
            } else {
                for (j, part) in path.split('/').enumerate() {
                    current[j + 1] = previous[j] && component(p.as_bytes(), part.as_bytes());
                }
            }
            previous.copy_from_slice(current);
        }
        previous[previous.len() - 1]
    }
    let count = path.split('/').count() + 1;
    if count <= 20 {
        dynamic(
            pattern,
            path,
            &mut [false; 20][..count],
            &mut [false; 20][..count],
        )
    } else {
        dynamic(
            pattern,
            path,
            &mut vec![false; count],
            &mut vec![false; count],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn report_unknown_excludes_do_not_grant_source_access() {
        let mut inv = Inventory::default();
        inv.git = true;
        inv.tracked.insert("src/old.rs".into());
        inv.parents.insert("src".into());
        inv.rules(b"!/src/\n!/src/added.rs\n*.private\n").unwrap();
        assert_eq!(inv.inclusion("src/old.rs", false).unwrap(), Some(true));
        assert_eq!(inv.inclusion("src/added.rs", false).unwrap(), Some(true));
        assert_eq!(inv.inclusion("src/key.private", false).unwrap(), Some(false));
        assert_eq!(inv.inclusion("src/unknown.rs", false).unwrap(), None);
        assert!(inv.include("src/unknown.rs", false).is_err());
        assert!(inv.inclusion("src/old.rs", true).is_err());
        assert!(inv.inclusion("src", false).is_err());
        assert!(inv.inclusion("src/α.rs", false).is_err());
    }

    #[::core::prelude::v1::test]
    fn ignore_trailing_spaces_preserve_quoted_suffixes() {
        let mut inventory = Inventory::default();
        inventory.rules(b"  \n*.log   \n!keep.log  \n").unwrap();
        assert_eq!(inventory.decision("other.log", false), Some(false));
        assert_eq!(inventory.decision("keep.log", false), Some(true));
        inventory.rules(b"secret\\  \n").unwrap();
        assert_eq!(inventory.decision("secret ", false), Some(false));
        assert_eq!(inventory.decision("secret", false), None);
        assert!(inventory.rules(b"broken\\").is_err());
    }

    #[::core::prelude::v1::test]
    fn git_ignore_literal_and_class_reference_cases() {
        // Observations from Git for Windows 2.49 check-ignore --no-index
        // using a disposable checkout with no global excludes.
        let mut inventory = Inventory::default();
        inventory.git = true;
        inventory.no_global = true;
        inventory
            .rules(
                br"build output/
temporary\ files/*.log
cache[._-]v[0-9].tmp
[^0-9]file
\#sample
\!draft
draft\[1\].txt
backup (old)/*.log
*.map
!keep.map
ab[ -]cd
metadata/
!metadata/old.md
logs/**
!logs/
!logs/important.txt
",
            )
            .unwrap();
        for path in [
            "build output/a.txt",
            "temporary files/a.log",
            "cache_v0.tmp",
            "cache-v8.tmp",
            "cache.v4.tmp",
            "afile",
            "#sample",
            "!draft",
            "draft[1].txt",
            "backup (old)/a.log",
            "app.map",
            "ab cd",
            "ab-cd",
            "metadata/old.md",
            "logs/debug.txt",
        ] {
            assert!(!inventory.include(path, false).unwrap(), "{path}");
        }
        for path in [
            "temporary files/a.txt",
            "cachexv2.tmp",
            "1file",
            "draft1.txt",
            "backup (old)/nested/a.log",
            "keep.map",
            "abacd",
            "logs/important.txt",
        ] {
            assert!(inventory.include(path, false).unwrap(), "{path}");
        }
        inventory
            .rules("\u{feff}**\n!keep.md\n".as_bytes())
            .unwrap();
        assert!(!inventory.include("other.md", false).unwrap());
        assert!(inventory.include("keep.md", false).unwrap());
        assert!(!inventory.include("blocked/keep.md", false).unwrap());
    }

    #[::core::prelude::v1::test]
    fn double_star_rules_and_last_match() {
        for (pattern, path, expected) in [
            ("**/foo", "foo", true),
            ("**/foo", "a/b/foo", true),
            ("a/**/b", "a/b", true),
            ("a/**/b", "a/x/y/b", true),
            ("a/**", "a", false),
            ("a/**", "a/x/y", true),
            ("a/**/b", "a/x/c", false),
        ] {
            assert_eq!(matches_rule(pattern, path), expected, "{pattern} {path}");
        }
        for pattern in ["a**b", "a/***/b", "a/**/**/b", "a//b"] {
            assert!(!supported_double_star(pattern), "{pattern}");
        }
        assert!(matches_rule("src/*.rs", "src/lib.rs"));
        assert!(!matches_rule("src/*.rs", "src/deep/lib.rs"));
        let deep = format!("{}foo", "x/".repeat(25));
        assert!(matches_rule("**/foo", &deep));
        let mut inventory = Inventory::default();
        inventory.no_global = true;
        inventory
            .rules(b"**/*.log\n!**/keep.log\n**/private/*.log\n")
            .unwrap();
        assert_eq!(inventory.decision("keep.log", false), Some(true));
        assert_eq!(inventory.decision("x/keep.log", false), Some(true));
        assert_eq!(inventory.decision("x/private/keep.log", false), Some(false));
        inventory.rules(b"blocked/\n!blocked/keep.log\n").unwrap();
        inventory.git = true;
        assert_eq!(inventory.include("blocked/keep.log", false).unwrap(), false);
    }

    #[::core::prelude::v1::test]
    fn scoped_rules_do_not_leak_to_siblings_or_reinclude_parents() {
        let mut inventory = Inventory::default();
        inventory.git = true;
        inventory.no_global = true;
        inventory.rules(b"*.log\nblocked/\n").unwrap();
        inventory
            .scoped_rules(b"!keep.log\n/local.txt\n", "one")
            .unwrap();
        assert_eq!(inventory.include("one/keep.log", false).unwrap(), true);
        assert_eq!(inventory.include("two/keep.log", false).unwrap(), false);
        assert_eq!(inventory.include("one/local.txt", false).unwrap(), false);
        assert_eq!(inventory.include("one/sub/local.txt", false).unwrap(), true);
        inventory.scoped_rules(b"!keep.log\n", "blocked").unwrap();
        assert_eq!(inventory.include("blocked/keep.log", false).unwrap(), false);
        assert!(inventory.scoped_rules(b"[bad\n", "one").is_err());
        let mut reopened = Inventory::default();
        reopened.git = true;
        reopened.no_global = true;
        reopened
            .rules(b"blocked/\n!blocked/\nblocked/*\n!blocked/keep.log\n")
            .unwrap();
        assert!(reopened.include("blocked/keep.log", false).unwrap());
        assert!(!reopened.include("blocked/other.log", false).unwrap());
    }

    #[::core::prelude::v1::test]
    fn scoped_ascii_classes_and_invalid_syntax() {
        let mut inventory = Inventory::default();
        inventory.git = true;
        inventory.no_global = true;
        inventory
            .scoped_rules(b"file[0-9].log\n!file[!3-5].log\n", "src")
            .unwrap();
        for (path, included) in [
            ("src/file4.log", false),
            ("src/file2.log", true),
            ("other/file4.log", true),
        ] {
            assert_eq!(inventory.include(path, false).unwrap(), included);
        }
        for pattern in [
            "[",
            "[]",
            "[!]",
            "[z-a]",
            "[A-z]",
            "[a/b]",
            "[[:digit:]]",
            "[a\\b]",
            "[a]x]",
        ] {
            assert!(!supported_pattern(pattern), "{pattern}");
        }
        assert!(matches_rule("a*[a-c]?.txt", "axyb1.txt"));
        assert!(!matches_rule("a*[!a-c].txt", "ab.txt"));
    }
}
