//! Parse a single already reviewed UTF-8 snapshot. No path resolution,
//! project configuration, language server, plug-ins or evaluation.
use std::{
    ops::ControlFlow,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use tree_sitter::{Node, ParseOptions, Parser};

pub(super) struct Entry {
    pub start: usize,
    pub end: usize,
    pub label: &'static str,
    pub message: Option<String>,
}

fn symbol<'a>(node: Node<'a>) -> Option<(&'static str, Node<'a>)> {
    let label = match node.kind() {
        "function_declaration" | "function_signature" | "generator_function_declaration" => {
            "Function"
        }
        "method_definition" | "method_signature" | "abstract_method_signature" => "Method",
        "class_declaration" | "abstract_class_declaration" => "Class",
        "interface_declaration" => "Interface",
        "type_alias_declaration" => "Type",
        "enum_declaration" => "Enum",
        "enum_assignment" => "Enum member",
        "property_identifier" | "identifier"
            if node.parent().is_some_and(|p| p.kind() == "enum_body") =>
        {
            return Some(("Enum member", node));
        }
        "internal_module" | "module" => "Namespace",
        "public_field_definition" | "field_definition" | "property_signature" => "Property",
        "variable_declarator" => match node.child_by_field_name("value").map(|v| v.kind()) {
            Some("arrow_function" | "function_expression" | "generator_function") => "Function",
            Some("class") => "Class",
            _ => "Binding",
        },
        _ => return None,
    };
    let name = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("property"))?;
    if name.is_missing()
        || name.has_error()
        || name.end_byte() <= name.start_byte()
        || name.end_byte() - name.start_byte() > 400
        || name.start_position().row != name.end_position().row
        || matches!(
            name.kind(),
            "object_pattern" | "array_pattern" | "computed_property_name"
        )
    {
        return None;
    }
    Some((label, name))
}

// Missing tokens are zero-width. Anchor them to a nearby real scalar for the
// existing verified source viewer, but report the insertion point separately.
fn diagnostic(text: &str, node: Node<'_>) -> Option<Entry> {
    let offset = node.start_byte();
    let before = text.get(..offset)?;
    let line = node.start_position().row + 1;
    let column = before.rsplit('\n').next()?.encode_utf16().count() + 1;
    let (start, ch) = text
        .get(offset..)?
        .char_indices()
        .find(|(_, c)| !matches!(c, '\r' | '\n'))
        .map(|(i, c)| (offset + i, c))
        .or_else(|| {
            before
                .char_indices()
                .rev()
                .find(|(_, c)| !matches!(c, '\r' | '\n'))
        })?;
    let detail = if node.is_missing() {
        format!("Missing {}", node.kind())
    } else {
        "Unexpected syntax".to_string()
    };
    Some(Entry {
        start,
        end: start + ch.len_utf8(),
        label: "Syntax",
        message: Some(format!("{detail} at line {line}, column {column}")),
    })
}

fn symbol_rank(name: &str, needle: &str) -> Option<u8> {
    let lower = name.to_lowercase();
    if lower == needle {
        return Some(0);
    }
    if lower.starts_with(needle) {
        return Some(1);
    }
    if lower.contains(needle) {
        return Some(2);
    }
    let mut initials = String::new();
    let mut boundary = true;
    let mut previous_lower = false;
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric()
            && (boundary
                || (c.is_uppercase()
                    && (previous_lower || chars.peek().is_some_and(|n| n.is_lowercase()))))
        {
            initials.extend(c.to_lowercase());
        }
        boundary = !c.is_alphanumeric();
        previous_lower = c.is_lowercase() || c.is_numeric();
    }
    initials.starts_with(needle).then_some(3)
}

pub(super) fn rank(name: &str, needle: &str) -> u8 {
    symbol_rank(name, needle).unwrap_or(4)
}

fn parse_snapshot(path: &str, text: &str, cancel: &AtomicBool, deadline: Instant) -> Option<tree_sitter::Tree> {
    let grammar = match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX,
        "ts" | "mts" | "cts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        "js" | "jsx" | "mjs" | "cjs" => tree_sitter_javascript::LANGUAGE,
        _ => return None,
    };
    let expired = || cancel.load(Ordering::Acquire) || Instant::now() >= deadline;
    if expired() {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&grammar.into()).ok()?;
    let mut progress = |_: &tree_sitter::ParseState| {
        if expired() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let tree = parser.parse_with_options(
        &mut |offset, _| text.as_bytes().get(offset..).unwrap_or_default(),
        None,
        Some(options),
    )?;
    (!expired()).then_some(tree)
}

#[path = "closed_source_initializer.rs"]
mod initializer;
pub(super) use initializer::initializer_shape;

pub(super) fn read(
    path: &str,
    text: &str,
    diagnostics: bool,
    symbol_query: Option<&str>,
    limit: usize,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Option<(Vec<Entry>, bool)> {
    let expired = || cancel.load(Ordering::Acquire) || Instant::now() >= deadline;
    let tree = parse_snapshot(path, text, cancel, deadline)?;
    let mut rows = Vec::new();
    let mut cursor = tree.walk();
    let mut visited = 0usize;
    loop {
        visited += 1;
        if visited % 128 == 0 && expired() {
            return None;
        }
        let node = cursor.node();
        let row = if diagnostics {
            if node.is_missing() || node.is_error() {
                diagnostic(text, node)
            } else {
                None
            }
        } else {
            symbol(node).map(|(label, name)| Entry {
                start: name.start_byte(),
                end: name.end_byte(),
                label,
                message: None,
            })
        };
        if let Some(entry) = row.filter(|e| {
            symbol_query.is_none_or(|needle| {
                text.get(e.start..e.end)
                    .is_some_and(|name| symbol_rank(name, needle).is_some())
            })
        }) {
            if rows.len() >= limit {
                return Some((rows, true));
            }
            rows.push(entry);
        }
        if (!diagnostics || node.has_error()) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Some((rows, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bounded_outline_and_filtered_symbols() {
        let source = "/* class Ignored {} */\r\ninterface Mode { maybe: boolean }\nexport const HistoryTools = () => <div>🌙</div>;";
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(3);
        let scan =
            |query, limit| read("Panel.tsx", source, false, query, limit, &stop, deadline).unwrap();
        let (outline, truncated) = scan(None, 100);
        assert!(!truncated);
        assert_eq!(
            outline
                .iter()
                .map(|e| &source[e.start..e.end])
                .collect::<Vec<_>>(),
            ["Mode", "maybe", "HistoryTools"]
        );
        let (picked, more) = scan(Some("ht"), 1);
        assert!(!more);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].label, "Function");
        assert!(scan(None, 1).1);
        assert_eq!(rank("HistoryTools", "historytools"), 0);
        assert_eq!(rank("HistoryTools", "hist"), 1);
        assert_eq!(rank("HistoryTools", "tools"), 2);
        assert_eq!(rank("HTTPClient", "hc"), 3);
        assert!(read("ignored.txt", source, false, None, 1, &stop, deadline).is_none());
    }

    #[test]
    fn diagnostics_keep_real_anchors_and_respect_cancellation() {
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(3);
        let source = "const moon = '🌙';\r\nfunction unfinished() {";
        let (rows, more) = read("broken.ts", source, true, None, 10, &stop, deadline).unwrap();
        assert!(!more);
        assert_eq!(rows.len(), 1);
        assert_eq!(&source[rows[0].start..rows[0].end], "{");
        assert!(rows[0].message.as_ref().unwrap().contains("line 2"));
        stop.store(true, Ordering::Release);
        assert!(read("broken.ts", source, true, None, 10, &stop, deadline).is_none());
    }
}
