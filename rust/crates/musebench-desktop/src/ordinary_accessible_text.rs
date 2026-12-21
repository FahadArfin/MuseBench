use unicode_segmentation::UnicodeSegmentation;

pub(super) fn accessible_message_chunks(text: &str) -> Vec<String> {
    const MAX_CHARS: usize = 1024;
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0;
    for cluster in text.graphemes(true) {
        let size = cluster.chars().count();
        if count > 0 && count + size > MAX_CHARS {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
        if size <= MAX_CHARS {
            current.push_str(cluster);
            count += size;
        } else {
            // An unbounded sequence of combining marks can itself exceed a
            // label. Preserve every scalar while enforcing the hard limit.
            for ch in cluster.chars() {
                if count == MAX_CHARS {
                    chunks.push(std::mem::take(&mut current));
                    count = 0;
                }
                current.push(ch);
                count += 1;
            }
        }
    }
    if !current.is_empty() || chunks.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessible_message_chunks_keep_clusters_and_crlf_together() {
        let prefix = "a".repeat(1023);
        for cluster in ["e\u{301}", "\r\n", "🧑🏽‍💻", "🇺🇸"] {
            let text = format!("{prefix}{cluster}tail");
            let parts = accessible_message_chunks(&text);
            assert_eq!(parts[0], prefix);
            assert!(parts[1].starts_with(cluster));
            assert_eq!(parts.concat(), text);
        }
        let giant = format!("z{}!", "\u{301}".repeat(2200));
        let parts = accessible_message_chunks(&giant);
        assert!(parts.iter().all(|s| (1..=1024).contains(&s.chars().count())));
        assert_eq!(parts.concat(), giant);
    }
}
