const LIMIT: usize = 16_000;

pub(crate) fn valid_arguments(value: &str) -> bool {
    value.len() <= 4096 && !value.chars().any(char::is_control)
}

fn token(after: &str) -> Option<&str> {
    let end = after
        .bytes()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
        .count();
    let name = &after[..end];
    (name == "ARGUMENTS" || (!name.is_empty() && name.bytes().all(|c| c.is_ascii_digit())))
        .then_some(name)
}

pub(crate) fn has_arguments(text: &str) -> bool {
    text.split('$').skip(1).any(|after| token(after).is_some())
}

fn words(raw: &str) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in raw.chars() {
        if c.is_whitespace() && !quoted {
            if started {
                result.push(std::mem::take(&mut word));
                started = false;
            }
            continue;
        }
        started = true;
        if c == '"' {
            quoted = !quoted;
        } else {
            word.push(c);
        }
    }
    if quoted {
        return Err("Close the double quote to finish the argument.".into());
    }
    if started {
        result.push(word);
    }
    Ok(result)
}

// Only scan the saved text. Inserted arguments are always opaque strings.
pub(crate) fn expand(text: &str, raw: &str) -> Result<String, String> {
    if !valid_arguments(raw) || raw.trim().is_empty() {
        return Err("Enter one line of arguments (up to 4,096 bytes).".into());
    }
    let mut result = String::new();
    let mut size = 0;
    let mut append = |s: &str| -> Result<(), String> {
        size += s.encode_utf16().take(LIMIT + 1).count();
        if size > LIMIT || s.contains('\0') {
            return Err(
                "Use shorter text without NUL characters (16,000 UTF-16 units maximum).".into(),
            );
        }
        result.push_str(s);
        Ok(())
    };
    let mut parts = text.split('$');
    append(parts.next().unwrap_or_default())?;
    let mut positional = None;
    for after in parts {
        let Some(name) = token(after) else {
            append("$")?;
            append(after)?;
            continue;
        };
        if name == "ARGUMENTS" {
            append(raw)?;
        } else {
            if name.starts_with('0') || name.len() > 2 {
                return Err("Use $1 through $99 for positional arguments.".into());
            }
            let index = name.parse::<usize>().expect("one or two ASCII digits");
            let args = positional
                .get_or_insert_with(|| words(raw))
                .as_ref()
                .map_err(Clone::clone)?;
            append(
                args.get(index - 1)
                    .ok_or_else(|| format!("Enter argument ${index}."))?,
            )?;
        }
        append(&after[name.len()..])?;
    }
    if result.trim().is_empty() {
        return Err("The expanded prompt is empty.".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_words_and_raw_tail() {
        let raw = r#""two words" C:\src\a  "" 🦀"#;
        assert_eq!(
            expand("$2 $1 ($3)$4 $1 | $ARGUMENTS", raw).unwrap(),
            format!("C:\\src\\a two words ()🦀 two words | {raw}")
        );
        assert_eq!(expand("$10", "a b c d e f g h i j").unwrap(), "j");
    }

    #[test]
    fn literal_input_and_boundaries() {
        let raw = "$1 $ARGUMENTS @file !`cmd`";
        assert_eq!(expand("$ARGUMENTS", raw).unwrap(), raw);
        assert_eq!(expand("$1", "$2").unwrap(), "$2");
        let text = "$HOME $ARGUMENTS_MORE $1foo @file !`cmd`";
        assert!(!has_arguments(text));
        assert_eq!(expand(text, "x").unwrap(), text);
        assert!(has_arguments("do $1."));
    }

    #[test]
    fn incomplete_or_invalid() {
        for (text, raw) in [
            ("$1", "\"open"),
            ("$2", "one"),
            ("$0", "a"),
            ("$100", "a"),
            ("$1", "\"\""),
            ("$1", "  "),
            ("$ARGUMENTS", "x\ny"),
            ("$1", "x\0"),
        ] {
            assert!(expand(text, raw).is_err());
        }
    }

    #[test]
    fn bounded_unicode_expansion() {
        let raw = "🦀".repeat(1000);
        assert!(expand(&"$1".repeat(8), &raw).is_ok());
        assert!(expand(&"$1".repeat(9), &raw).is_err());
        assert!(expand("$ARGUMENTS", &"a".repeat(4097)).is_err());
    }
}
