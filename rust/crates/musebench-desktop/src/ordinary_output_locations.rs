#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub path: String,
    pub line: usize,
}

fn number(text: &str) -> Option<usize> {
    if text.len() > 7 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&n| n > 0)
}

fn parse(text: &str) -> Option<Location> {
    let text = text.trim_start_matches([' ', '\t']);
    if let Some(frame) = text.strip_prefix("at ") {
        let (target, delimited) = if frame.ends_with(')') {
            let (function, target) = frame.strip_suffix(')')?.rsplit_once(" (")?;
            if function.is_empty() || function.contains(['(', ')']) { return None; }
            (target, true)
        } else {
            (frame, false)
        };
        // The parentheses separate a function from a relative path containing
        // spaces. Bare frames remain whitespace-free to avoid ambiguous links.
        if target.bytes().any(|b| b == b'\t' || b == b'\r' || b == b'\n')
            || !delimited && target.contains(' ') { return None; }
        let (path, column) = target.rsplit_once(':')?;
        number(column)?;
        let (path, line) = path.rsplit_once(':')?;
        number(line)?;
        if path.contains(':') { return None; }
        return parse(target);
    }
    let text = text.strip_prefix("--> ").unwrap_or(text);
    let (head, tail) = text.split_once(':')?;
    let (path, line) = if let Some(pair) = head.trim_end().strip_suffix(')') {
        let (path, position) = pair.rsplit_once('(')?;
        let line = if let Some((row, col)) = position.split_once(',') {
            number(col)?;
            number(row)?
        } else {
            number(position)?
        };
        (path, line)
    } else {
        let mut fields = tail.split(':');
        let line = number(fields.next()?)?;
        if let Some(col) = fields.next() {
            if !col.starts_with([' ', '\t']) && !col.is_empty() {
                number(col)?;
            }
        }
        (head, line)
    };
    let path = path.replace('\\', "/");
    let path = path.strip_prefix("./").unwrap_or(&path);
    if path.len() > 300
        || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b" /._-+@".contains(&b))
        || path.split('/').any(|part| part.is_empty() || part.trim() != part || part.ends_with('.'))
    {
        return None;
    }
    Some(Location { path: path.to_owned(), line })
}

pub(super) fn locations(
    text: &str, first: bool, last: bool, verified: impl Fn(&str) -> bool,
) -> Vec<Location> {
    let mut result = Vec::new();
    let mut rows = text.split('\n');
    // A partial path at a page boundary could be a valid but unrelated shorter name.
    if !first { rows.next(); }
    if !last { rows.next_back(); }
    for row in rows {
        if let Some(loc) = parse(row.strip_suffix('\r').unwrap_or(row)) {
            if !result.contains(&loc) && verified(&loc.path) {
                result.push(loc);
                if result.len() == 8 { break; }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn output_locations_match_exact_inventory_and_deduplicate() {
        let log = " --> src/a.rs:4:1\n./src/a.rs:4:2: warning\r\nsrc\\my file.ts(9,2): error\na.rs:7\nSrc/a.rs:9";
        let hits = locations(log, true, true, |p| matches!(p, "src/a.rs" | "src/my file.ts"));
        assert_eq!(hits, vec![
            Location { path: "src/a.rs".into(), line: 4 },
            Location { path: "src/my file.ts".into(), line: 9 },
        ]);
    }

    #[::core::prelude::v1::test]
    fn output_locations_reject_unsafe_and_invalid_targets() {
        for row in ["C:\\a:1", "/src/a:1", "\\\\host\\a:1", "https://site:3", "file:///a:2",
            "../a:9", "a/../b:4", "a//b:3", "a:0", "a:1:0", "a:-1", "a:999999999999",
            "a\u{202e}.rs:1", "a#b:2", "a%2fb:7", "a\0.rs:3", "a:stream:4"] {
            assert!(parse(row).is_none(), "{row}");
        }
    }

    #[::core::prelude::v1::test]
    fn node_frames_are_strict_and_use_exact_inventory() {
        let log = "    at fn (src/a.js:12:3)\n    at src/a.js:1:2\n    at fn (Src/a.js:2:3)";
        assert_eq!(locations(log, true, true, |p| p == "src/a.js"), vec![
            Location { path: "src/a.js".into(), line: 12 },
            Location { path: "src/a.js".into(), line: 1 },
        ]);
        for row in ["at fn (https://site/a.js:1:2)", "at /src/a.js:1:2",
            "at fn (../a.js:1:2)", "at fn (a/../b.js:1:2)",
            "at fn src/a.js:1:2", "at fn (src/a.js:1:2) extra",
            "at src/a.js:1", "at src/a.js:1:0", "at C:\\a.js:1:2"] {
            assert!(parse(row).is_none(), "{row}");
        }
    }

    #[::core::prelude::v1::test]
    fn parenthesized_frames_with_spaces_require_exact_inventory() {
        let log = "    at fn (src/my file.js:12:3)\n    at fn (src/other file.js:8:2)\n    at src/my file.js:3:1";
        assert_eq!(locations(log, true, true, |p| p == "src/my file.js"), vec![
            Location { path: "src/my file.js".into(), line: 12 },
        ]);
        for row in ["at fn (C:\\work space\\a.js:1:2)", "at fn (../my file.js:1:2)",
            "at fn (src/my\tfile.js:1:2)", "at src/my file.js:1:2", "at fn (src/my file.js:1:0)"] {
            assert!(parse(row).is_none(), "{row}");
        }
    }

    #[::core::prelude::v1::test]
    fn output_locations_skip_partial_lines_and_bound_links() {
        let hits = locations("a:1\na:2\na:3", false, false, |_| true);
        assert_eq!(hits, vec![Location { path: "a".into(), line: 2 }]);
        let log = (1..20).map(|n| format!("a:{n}\n")).collect::<String>();
        assert_eq!(locations(&log, true, true, |_| true).len(), 8);
    }
}
