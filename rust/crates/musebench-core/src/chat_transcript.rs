//! Markdown rendering and portable conversation archives. The Markdown input
//! contains the title, request and messages from the same controller revision.
pub mod archive;
pub mod dataset;
pub mod share;
pub const SOURCE_LIMIT: usize = 32 * 1024 * 1024 + 16;
const EXPORT_LIMIT: usize = 16 * 1024 * 1024;

// Fields use a little-endian UTF-8 byte length so a long line, a literal NUL
// or Markdown in the source survives transport without escaping or splitting.
fn field<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (size, rest) = input.split_at_checked(4)?;
    let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
    let (text, rest) = rest.split_at_checked(size)?;
    std::str::from_utf8(text).ok()?;
    *input = rest;
    Some(text)
}

fn append(output: &mut Vec<u8>, bytes: &[u8], limit: usize) -> Option<()> {
    if bytes.len() > limit.checked_sub(output.len())? {
        return None;
    }
    output.extend_from_slice(bytes);
    Some(())
}

/// Append the entire export to a fresh caller-owned buffer. Discard the buffer
/// on failure. The desktop uses a zeroizing buffer for both source and output.
pub fn render(mut source: &[u8], output: &mut Vec<u8>) -> Option<()> {
    if !output.is_empty() || source.len() > SOURCE_LIMIT {
        return None;
    }
    let title = field(&mut source)?;
    let request = field(&mut source)?;
    for part in [b"# ".as_slice(), title, b"\n\n## You\n\n", request, b"\n\n"] {
        append(output, part, EXPORT_LIMIT)?;
    }
    let mut first_user = true;
    let mut wrote_message = false;
    while let Some((&role, rest)) = source.split_first() {
        source = rest;
        let text = field(&mut source)?;
        let heading = match role {
            0 => b"## Muse\n\n".as_slice(),
            1 | 2 => {
                // Role 2 records exact equality in the source string encoding.
                if role == 2 && text != request {
                    return None;
                }
                let first = std::mem::replace(&mut first_user, false);
                if first && role == 2 {
                    continue;
                }
                b"## You\n\n"
            }
            _ => return None,
        };
        if wrote_message {
            append(output, b"\n\n", EXPORT_LIMIT)?;
        }
        append(output, heading, EXPORT_LIMIT)?;
        append(output, text, EXPORT_LIMIT)?;
        wrote_message = true;
    }
    append(output, b"\n", EXPORT_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field_bytes(source: &mut Vec<u8>, text: &str) {
        source.extend_from_slice(&(text.len() as u32).to_le_bytes());
        source.extend_from_slice(text.as_bytes());
    }

    #[test]
    fn matches_current_chat_markdown_and_suppresses_only_the_first_duplicate() {
        let mut source = Vec::new();
        field_bytes(&mut source, "Cold 🌙");
        field_bytes(&mut source, "hello");
        for (role, text) in [(0, "first"), (2, "hello"), (2, "hello"), (1, "line\r\n\0")] {
            source.push(role);
            field_bytes(&mut source, text);
        }
        let mut result = Vec::new();
        assert_eq!(render(&source, &mut result), Some(()));
        assert_eq!(result, "# Cold 🌙\n\n## You\n\nhello\n\n## Muse\n\nfirst\n\n## You\n\nhello\n\n## You\n\nline\r\n\0\n".as_bytes());
        source.pop();
        assert!(render(&source, &mut Vec::new()).is_none());
    }
}
