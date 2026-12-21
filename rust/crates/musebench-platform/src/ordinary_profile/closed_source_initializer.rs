//! A bounded syntax hint for a single resolved variable. Never evaluate source
//! or read project configuration. Unsupported nodes suppress the entire hint.
use super::{parse_snapshot, AtomicBool, Instant, Node, Ordering};
use std::collections::BTreeSet;

pub(crate) fn initializer_shape(
    path: &str,
    text: &str,
    at: usize,
    symbol: &str,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Option<String> {
    let tree = parse_snapshot(path, text, cancel, deadline)?;
    let end = at.checked_add(symbol.len())?;
    let root = tree.root_node();
    if root.has_error() || text.get(at..end)? != symbol {
        return None;
    }
    let name = root.named_descendant_for_byte_range(at, end)?;
    let decl = name.parent()?;
    if name.kind() != "identifier"
        || name.byte_range() != (at..end)
        || decl.kind() != "variable_declarator"
        || decl.child_by_field_name("name")? != name
        || decl.child_by_field_name("type").is_some()
    {
        return None;
    }
    let value = decl.child_by_field_name("value")?;
    if value.byte_range().len() > 4096 {
        return None;
    }
    let shape = describe(value, text, 0, &mut 96)?;
    (shape.len() <= 320 && !cancel.load(Ordering::Acquire) && Instant::now() < deadline)
        .then_some(shape)
}

fn describe(node: Node<'_>, text: &str, depth: usize, left: &mut usize) -> Option<String> {
    if depth > 6 || node.child_count() > 64 {
        return None;
    }
    *left = left.checked_sub(1)?;
    let nested = |value, left: &mut usize| describe(value, text, depth + 1, left);
    let shape = match node.kind() {
        "string" | "template_string" => "string".into(),
        "number" if text.get(node.byte_range())?.ends_with('n') => "bigint".into(),
        "number" => "number".into(),
        "true" | "false" => "boolean".into(),
        "null" => "null".into(),
        "regex" => "RegExp".into(),
        "arrow_function" | "function_expression" | "generator_function" => "function".into(),
        "parenthesized_expression" if node.named_child_count() == 1 => {
            nested(node.named_child(0)?, left)?
        }
        "unary_expression" => {
            let argument = node.child_by_field_name("argument")?;
            match text.get(node.child_by_field_name("operator")?.byte_range())? {
                "!" => "boolean".into(),
                "typeof" => "string".into(),
                "-" if argument.kind() == "number" => nested(argument, left)?,
                _ => return None,
            }
        }
        "ternary_expression" => {
            let a = nested(node.child_by_field_name("consequence")?, left)?;
            let b = nested(node.child_by_field_name("alternative")?, left)?;
            if a == b {
                a
            } else {
                format!("{a} | {b}")
            }
        }
        "array" => {
            let mut types = BTreeSet::new();
            let mut waiting = true;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                match child.kind() {
                    "[" | "]" | "comment" => continue,
                    "," if !waiting => waiting = true,
                    "," => return None, // sparse array
                    _ if waiting => {
                        types.insert(nested(child, left)?);
                        waiting = false;
                    }
                    _ => return None,
                }
            }
            if types.is_empty() || types.len() > 6 {
                return None;
            }
            format!(
                "Array<{}>",
                types.into_iter().collect::<Vec<_>>().join(" | ")
            )
        }
        "object" => {
            let mut fields = Vec::new();
            let mut keys = BTreeSet::new();
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.kind() == "comment" {
                    continue;
                }
                if child.kind() != "pair" || fields.len() >= 12 {
                    return None;
                }
                let key = child.child_by_field_name("key")?;
                if key.kind() != "property_identifier" {
                    return None;
                }
                let name = text.get(key.byte_range())?;
                if name.len() > 48
                    || name == "__proto__"
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
                    || !keys.insert(name)
                {
                    return None;
                }
                let ty = nested(child.child_by_field_name("value")?, left)?;
                fields.push(format!("{name}: {ty}"));
            }
            format!("{{ {} }}", fields.join(", "))
        }
        _ => return None,
    };
    (shape.len() <= 320).then_some(shape)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn hint(s: &str) -> Option<String> {
        initializer_shape(
            "src/example.ts",
            s,
            s.find("card")?,
            "card",
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(2),
        )
    }

    #[test]
    fn initializer_shapes_are_bounded_and_exclude_values() {
        let text = "/* 🌱 */ export const card = { label: 'private', ids: [1, 2], ready: true, price: -9 };";
        assert_eq!(
            hint(text).as_deref(),
            Some("{ label: string, ids: Array<number>, ready: boolean, price: number }")
        );
        assert_eq!(
            hint("const card = [42, 'secret', 9];").as_deref(),
            Some("Array<number | string>")
        );
        assert_eq!(
            hint("const card = enabled ? 1n : null;").as_deref(),
            Some("bigint | null")
        );
        for value in [
            "[1,,2]",
            "{ x: 1, x: 2 }",
            "{ ...data }",
            "fetch(url)",
            "other",
            "[]",
            "1 as any",
            "[[[[[[[3]]]]]]]",
        ] {
            assert!(hint(&format!("let card = {value};")).is_none(), "{value}");
        }
        assert!(hint("const card: number = 3").is_none());
        assert!(hint("const card = {x:1").is_none());
        assert!(initializer_shape(
            "x.js",
            "const card=1",
            6,
            "card",
            &AtomicBool::new(true),
            Instant::now() + Duration::from_secs(2)
        )
        .is_none());
    }
}
