use super::{
    attachments::Assets, clean_char, deadline_check, fingerprint, prefix, timestamp, Conversation, Export, Message,
    portable::{archive_date, INVALID}, ArchiveDetails, ArchiveSource, CHAT_DETAILS,
    CONVERSATIONS, MESSAGES, MESSAGE_BYTES, TEXT_BYTES, SELECTED_MESSAGES,
    ARCHIVE_MESSAGE_BYTES, ARCHIVE_MESSAGE_UTF16, ARCHIVE_PART_IMAGE_BYTES,
    SELECTED_BYTES, SELECTED_INDEX_TERMS, SELECTED_ATTACHMENT_BYTES, CONVERSATION_ATTACHMENTS,
};
use crate::finance::money::{js_string, js_whitespace};
use regex::Regex;
use serde_json::{Map, Value};
use std::{collections::HashSet, sync::OnceLock, time::Instant};

const NO_ROWS: &str = "This file has no supported conversations.";
const TOO_MANY_ROWS: &str = "Export exceeds the 2,000-conversation limit. Choose a smaller export.";
const TOO_LARGE: &str = "A message exceeds the 1 MiB import limit.";
const UNTITLED: &str = "Untitled conversation";

pub(super) struct Reader {
    pub(super) output: Export,
    source_messages: usize,
    deadline: Instant,
}

impl Reader {
    pub(super) fn new(deadline: Instant) -> Self {
        Self {
            output: Export::default(),
            source_messages: 0,
            deadline,
        }
    }

    pub(super) fn plain(&mut self, text: &str, file_name: &str) -> Result<(), String> {
        if text.trim_matches(js_whitespace).is_empty() {
            self.output.skipped_conversations += 1;
            return Ok(());
        }
        if text.len() > MESSAGE_BYTES {
            return Err(TOO_LARGE.into());
        }
        // JavaScript /^#\s+(.+)$/m uses ECMAScript whitespace and line terminators.
        static HEADING: OnceLock<Regex> = OnceLock::new();
        let heading = HEADING.get_or_init(|| {
            Regex::new(concat!(
                r"(?:^|[\r\n\x{2028}\x{2029}])#",
                r"[\x09-\x0d \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}",
                r"\x{202f}\x{205f}\x{3000}\x{feff}]+([^\r\n\x{2028}\x{2029}]+)"
            ))
            .expect("static Markdown heading pattern")
        });
        let name = heading
            .captures(text)
            .and_then(|m| m.get(1))
            .map(|m| m.as_str())
            .unwrap_or_else(|| file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem));
        let mut item = self.begin("Text", 1)?;
        self.message(&mut item, "user", text, &Value::Null, None, std::iter::empty())?;
        item.title = title(name)?;
        self.finish(item)
    }

    pub(super) fn json(&mut self, text: &str, mut assets: Option<&mut Assets<'_>>) -> Result<(), String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        json_budget(text, self.deadline)?;
        let value: Value = serde_json::from_str(text)
            .map_err(|_| "Choose a valid JSON conversation export.")?;
        deadline_check(self.deadline)?;
        let portable = value["format"] == "musebench-conversations";
        let rows = if portable {
            if value["version"].as_f64() != Some(1.0) {
                return Err("Unsupported MuseBench conversation export version.".into());
            }
            value["conversations"].as_array().ok_or(NO_ROWS)?.as_slice()
        } else if let Some(rows) = value.as_array() {
            rows.as_slice()
        } else if value["mapping"].is_object() || value["chat_messages"].is_array() {
            std::slice::from_ref(&value)
        } else {
            return Err(NO_ROWS.into());
        };
        if rows.is_empty() && assets.is_none() {
            return Err(NO_ROWS.into());
        }
        if self.output.conversations.len() + self.output.skipped_conversations + rows.len()
            > CONVERSATIONS
        {
            return Err(TOO_MANY_ROWS.into());
        }
        for row in rows {
            deadline_check(self.deadline)?;
            if !row.is_object() {
                return Err("Unsupported conversation format.".into());
            }
            let mut item = if portable {
                let messages = row["messages"]
                    .as_array()
                    .ok_or("Unsupported portable conversation messages.")?;
                // Older portable v1 exports contain just messages. Never
                // downgrade a native bundle with inconsistent extra fields.
                if row.get("coverage").is_some() || row.get("requestOrigin").is_some()
                    || row.get("truncatedCaptures").is_some() || row.get("retainedArchiveSource").is_some()
                    || messages.iter().any(|m| m.get("ordinal").is_some() || m.get("retainedArchiveOrdinal").is_some())
                {
                    if row.get("retainedCopyOmissions").is_some() {
                        return Err("Invalid retained-copy omission metadata.".into());
                    }
                    self.archive(row, messages, assets.as_deref_mut())?;
                    continue;
                }
                let mut item = self.portable(messages, assets.as_deref_mut())?;
                if let Some(value) = row.get("retainedCopyOmissions") {
                    let obj = value.as_object().filter(|v| v.len() == 2
                        && v.contains_key("omittedMessages") && v.contains_key("omittedBlocks"))
                        .ok_or("Invalid retained-copy omission metadata.")?;
                    let count = |key: &str| -> Result<Option<u64>, String> {
                        match &obj[key] {
                            Value::Null => Ok(None),
                            value => value.as_u64().filter(|n| *n <= 9_007_199_254_740_991)
                                .map(Some).ok_or_else(|| "Invalid retained-copy omission metadata.".into()),
                        }
                    };
                    item.retained_omissions = Some((count("omittedMessages")?, count("omittedBlocks")?));
                }
                item
            } else if let Some(mapping) = row["mapping"].as_object() {
                self.chatgpt(mapping, &row["current_node"], assets.as_deref_mut())?
            } else if let Some(messages) = row["chat_messages"].as_array() {
                self.claude(messages, assets.as_deref_mut())?
            } else {
                return Err("Unsupported conversation format. Choose a ChatGPT, Claude or MuseBench export.".into());
            };
            if item.messages.is_empty() {
                if self.output.conversations.len() + self.output.skipped_conversations >= CONVERSATIONS {
                    return Err(TOO_MANY_ROWS.into());
                }
                self.output.skipped_conversations += 1;
                continue;
            }
            let name = if row["title"].is_null() { &row["name"] } else { &row["title"] };
            item.title = if name.is_null() {
                UNTITLED.into()
            } else {
                title(&js_string(name).map_err(|_| "Invalid conversation title.")?)?
            };
            let source_id = match item.format.as_str() {
                "ChatGPT" => row["id"].as_str(),
                "Claude" => row["uuid"].as_str(),
                _ => None,
            };
            item.source_id = source_id.map(prefix).transpose()?;
            self.finish(item)?;
        }
        Ok(())
    }

    fn begin(&mut self, format: &str, total: usize) -> Result<Conversation, String> {
        self.source_messages += total;
        if self.source_messages > MESSAGES {
            return Err("Export exceeds the 50,000-message limit.".into());
        }
        Ok(Conversation {
            title: String::new(),
            format: format.to_owned(),
            source_id: None,
            messages: Vec::new(),
            text_bytes: 0,
            attachment_bytes: 0,
            image_bytes: 0,
            attachment_count: 0,
            index_terms: 0,
            omitted_messages: total,
            omitted_blocks: 0,
            retained_omissions: None,
            fingerprint: String::new(),
        })
    }

    fn finish(&mut self, mut item: Conversation) -> Result<(), String> {
        if self.output.conversations.len() + self.output.skipped_conversations >= CONVERSATIONS {
            return Err(TOO_MANY_ROWS.into());
        }
        item.omitted_messages = item.omitted_messages.saturating_sub(item.messages.len());
        if let Some((messages, blocks)) = item.retained_omissions {
            let add = |original: Option<u64>, extra: usize| -> Result<Option<u64>, String> {
                original.map(|value| value.checked_add(extra as u64)
                    .filter(|n| *n <= 9_007_199_254_740_991)
                    .ok_or_else(|| "Invalid retained-copy omission metadata.".into())).transpose()
            };
            item.retained_omissions = Some((add(messages, item.omitted_messages)?, add(blocks, item.omitted_blocks)?));
        }
        item.fingerprint = fingerprint(&item, self.deadline)?;
        self.output.conversations.push(item);
        Ok(())
    }

    fn message<'a>(
        &mut self,
        item: &mut Conversation,
        role: &str,
        text: &str,
        date: &Value,
        assets: Option<&mut Assets<'_>>,
        references: impl Iterator<Item = &'a Value>,
    ) -> Result<(), String> {
        deadline_check(self.deadline)?;
        if !matches!(role, "user" | "assistant") {
            return Ok(());
        }
        let attachments = match assets {
            Some(files) => files.for_message(references, &mut self.output, item, None)?,
            None => Vec::new(),
        };
        if attachments.is_empty() && text.trim_matches(js_whitespace).is_empty() {
            return Ok(());
        }
        // For valid Unicode, UTF-8 bytes always cover the UTF-16 unit count.
        if text.len() > MESSAGE_BYTES {
            return Err(TOO_LARGE.into());
        }
        self.push(item, Message {
            role: role.to_owned(),
            text: text.to_owned(),
            at: timestamp::date(date),
            attachments,
            capture_truncated: false,
            details: None,
        })
    }

    fn push(&mut self, item: &mut Conversation, message: Message) -> Result<(), String> {
        let text = &message.text;
        self.output.text_bytes += text.len();
        if self.output.text_bytes > TEXT_BYTES {
            return Err("Export exceeds the 16 MiB saved-text limit.".into());
        }
        item.text_bytes += text.len();
        item.index_terms += terms(text, self.deadline)?;
        item.messages.push(message);
        Ok(())
    }

    // Native exports can exceed one import transaction. Split only between
    // whole messages, preserving their original order and explicit omissions.
    fn archive(
        &mut self, row: &Value, messages: &[Value], mut assets: Option<&mut Assets<'_>>,
    ) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        let mut source = ArchiveSource::read(row)?;
        let retained_source: Option<ArchiveSource> = row.get("retainedArchiveSource")
            .map(|value| <ArchiveSource as serde::Deserialize>::deserialize(value).map_err(|_| INVALID))
            .transpose()?;
        let retained_first = if let Some(original) = &retained_source {
            let first = messages.first().and_then(|message| message["retainedArchiveOrdinal"].as_u64())
                .and_then(|n| usize::try_from(n).ok()).ok_or(INVALID)?;
            if !original.validates_retained_excerpt(&source, first) { return Err(INVALID.into()); }
            Some(first)
        } else { None };
        let title = row["title"].as_str().filter(|s| s.len() <= 4096 && !s.contains('\0'))
            .ok_or(INVALID)?;
        let mut current = self.begin("MuseBench", messages.len())?;
        current.omitted_messages = 0;
        let mut parts = Vec::new();
        let mut details_bytes = 0;
        let (mut truncated, mut withheld, mut notes, mut available, mut missing) = (0, 0, 0, 0, 0);
        for (index, record) in messages.iter().enumerate() {
            deadline_check(self.deadline)?;
            let mut details = ArchiveDetails::read(record, index + 1)?;
            if details.retained_archive_ordinal != retained_first.map(|first| first + index) {
                return Err(INVALID.into());
            }
            let text = record["text"].as_str().ok_or(INVALID)?;
            if text.len() > ARCHIVE_MESSAGE_BYTES || text.encode_utf16().count() > ARCHIVE_MESSAGE_UTF16 {
                return Err("An archived message exceeds the retained history limit.".into());
            }
            if text.contains('\0') || (details.initial_request && source.request_origin != "initial") {
                return Err(INVALID.into());
            }
            let capture_truncated = record["captureTruncated"] == true;
            truncated += usize::from(capture_truncated);
            withheld += usize::from(details.content_withheld);
            notes += details.notes.len();
            for reference in &details.references {
                notes += reference.comments.len();
                if reference.size.is_some() { available += 1; } else { missing += 1; }
            }
            let mut one = self.begin("MuseBench", 0)?;
            one.omitted_blocks = details.references.len();
            let attachments = match assets.as_deref_mut() {
                Some(files) => files.for_message(references(record, &["attachments"]),
                    &mut self.output, &mut one, Some(&mut details))?,
                None => Vec::new(),
            };
            let size = details.checked_size(&attachments).ok_or(INVALID)?;
            self.push(&mut one, Message {
                role: record["role"].as_str().ok_or(INVALID)?.to_owned(),
                text: text.to_owned(), at: archive_date(&record["at"])?,
                attachments, capture_truncated, details: Some(details),
            })?;
            if one.index_terms > SELECTED_INDEX_TERMS {
                return Err("One archived message exceeds 20,000 search terms. Its text cannot be imported intact.".into());
            }
            // Reserve space for the bounded source summary on the first row.
            // A long retained row can exceed the normal selection budget by
            // itself. Keep it whole in its own part, never create an empty part.
            if !current.messages.is_empty() && (current.messages.len() >= SELECTED_MESSAGES
                || current.text_bytes + one.text_bytes > SELECTED_BYTES
                || current.index_terms + one.index_terms > SELECTED_INDEX_TERMS
                || current.attachment_bytes + one.attachment_bytes > SELECTED_ATTACHMENT_BYTES
                || current.image_bytes + one.image_bytes > ARCHIVE_PART_IMAGE_BYTES
                || current.attachment_count + one.attachment_count > CONVERSATION_ATTACHMENTS
                || details_bytes + size + (if retained_source.is_some() { 2048 } else { 1024 }) > CHAT_DETAILS)
            {
                parts.push(current);
                current = self.begin("MuseBench", 0)?;
                details_bytes = 0;
            }
            details_bytes += size;
            current.messages.append(&mut one.messages);
            current.text_bytes += one.text_bytes;
            current.index_terms += one.index_terms;
            current.attachment_bytes += one.attachment_bytes;
            current.image_bytes += one.image_bytes;
            current.attachment_count += one.attachment_count;
            current.omitted_blocks += one.omitted_blocks;
        }
        if truncated != source.truncated_captures || notes != source.annotation_count
            || available != source.attachment_count || missing > source.unavailable_references
            || withheld > source.withheld_for_privacy
        { return Err(INVALID.into()); }
        parts.push(current);
        source.parts = parts.len();
        if self.output.conversations.len() + self.output.skipped_conversations + parts.len() > CONVERSATIONS {
            return Err(TOO_MANY_ROWS.into());
        }
        // Matching prefixes in two different exports must not make the first
        // part of the second chat disappear as a duplicate.
        let mut identity = Sha256::new();
        for (i, part) in parts.iter_mut().enumerate() {
            source.part = i + 1;
            part.title = title.to_owned();
            let first = part.messages.first_mut().ok_or(INVALID)?;
            let details = first.details.as_mut().ok_or(INVALID)?;
            details.source = Some(source.clone());
            details.retained_archive_source = retained_source.clone();
            details.checked_size(&first.attachments).ok_or(INVALID)?;
            if source.parts > 1 { identity.update(fingerprint(part, self.deadline)?); }
        }
        let digest = (source.parts > 1).then(|| format!("{:x}", identity.finalize()));
        for mut part in parts {
            part.source_id = digest.clone();
            self.finish(part)?;
        }
        Ok(())
    }

    fn portable(&mut self, messages: &[Value], mut assets: Option<&mut Assets<'_>>) -> Result<Conversation, String> {
        let mut item = self.begin("MuseBench", messages.len())?;
        for message in messages {
            item.omitted_blocks += entries(message, &["attachments", "files", "images", "annotations"]);
            self.message(
                &mut item,
                message["role"].as_str().unwrap_or_default(),
                message["text"].as_str().unwrap_or_default(),
                &message["at"],
                assets.as_deref_mut(),
                references(message, &["attachments", "files", "images"]),
            )?;
        }
        Ok(item)
    }

    fn claude(&mut self, messages: &[Value], mut assets: Option<&mut Assets<'_>>) -> Result<Conversation, String> {
        let mut item = self.begin("Claude", messages.len())?;
        for message in messages {
            let role = match message["sender"].as_str() {
                Some("human") => "user",
                Some(role) => role,
                None => "",
            };
            item.omitted_blocks += entries(message, &["attachments", "files"]);
            let joined;
            let text = match message["content"].as_array() {
                Some(parts) if !parts.is_empty() => {
                    joined = text_parts(parts, &mut item.omitted_blocks, self.deadline)?;
                    joined.as_str()
                }
                _ => message["text"].as_str().unwrap_or_default(),
            };
            self.message(
                &mut item, role, text, &message["created_at"], assets.as_deref_mut(),
                references(message, &["attachments", "files"])
                    .chain(content_references(&message["content"])),
            )?;
        }
        Ok(item)
    }

    fn chatgpt(
        &mut self,
        mapping: &Map<String, Value>,
        current: &Value,
        mut assets: Option<&mut Assets<'_>>,
    ) -> Result<Conversation, String> {
        let nodes = branch(mapping, current, self.deadline)?;
        // Count the complete source graph, even though only the selected branch survives.
        let total = mapping.values().filter(|node| !node["message"].is_null()).count();
        let mut item = self.begin("ChatGPT", total)?;
        for node in nodes {
            deadline_check(self.deadline)?;
            let m = &node["message"];
            if !m.is_object()
                || (!m["recipient"].is_null() && m["recipient"] != "all")
                || (!m["channel"].is_null() && m["channel"] != "final")
                || m["metadata"]["is_visually_hidden_from_conversation"] == true
            {
                continue;
            }
            item.omitted_blocks += entries(&m["metadata"], &["attachments"]);
            let text = match m["content"]["parts"].as_array() {
                Some(parts) => text_parts(parts, &mut item.omitted_blocks, self.deadline)?,
                None => {
                    item.omitted_blocks += 1;
                    String::new()
                }
            };
            self.message(
                &mut item,
                m["author"]["role"].as_str().unwrap_or_default(),
                &text,
                &m["create_time"],
                assets.as_deref_mut(),
                references(&m["metadata"], &["attachments"])
                    .chain(content_references(&m["content"]["parts"])),
            )?;
        }
        Ok(item)
    }
}

fn entries(message: &Value, fields: &[&str]) -> usize {
    fields.iter().filter_map(|field| message[*field].as_array()).map(Vec::len).sum()
}

fn references<'a>(message: &'a Value, fields: &'static [&'static str]) -> impl Iterator<Item = &'a Value> {
    fields.iter().filter_map(move |field| message[*field].as_array()).flatten()
}

fn content_references(parts: &Value) -> impl Iterator<Item = &Value> {
    parts.as_array().into_iter().flatten().filter(|v| v["type"] != "text" && (
        v["asset_pointer"].is_string() ||
        matches!(v["type"].as_str(), Some("image" | "file" | "document" | "attachment"))
    ))
}

fn text_parts(parts: &[Value], omitted: &mut usize, deadline: Instant) -> Result<String, String> {
    let mut text = String::new();
    let mut first = true;
    for (i, part) in parts.iter().enumerate() {
        if i % 1024 == 0 {
            deadline_check(deadline)?;
        }
        let value = if part["type"] == "text" { part["text"].as_str() } else { part.as_str() };
        if let Some(value) = value {
            if !first {
                text.push('\n');
            }
            text.push_str(value);
            first = false;
        } else {
            *omitted += 1;
        }
    }
    Ok(text)
}

fn title(value: &str) -> Result<String, String> {
    let cleaned: String = value.chars().map(clean_char).collect();
    let trimmed = cleaned.trim_matches(js_whitespace);
    prefix(if trimmed.is_empty() { UNTITLED } else { trimmed })
}

fn terms(text: &str, deadline: Instant) -> Result<usize, String> {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        Regex::new(r"[\p{L}\p{N}_]+").expect("static history word pattern")
    });
    let lower = crate::history_find::js_lowercase(text);
    let mut distinct = HashSet::new();
    for (i, word) in words.find_iter(&lower).enumerate() {
        if i % 1024 == 0 {
            deadline_check(deadline)?;
        }
        distinct.insert(word.as_str());
    }
    Ok(distinct.len())
}

fn branch<'a>(
    mapping: &'a Map<String, Value>,
    current: &'a Value,
    deadline: Instant,
) -> Result<Vec<&'a Value>, String> {
    if mapping.len() > MESSAGES {
        return Err("Conversation message limit exceeded.".into());
    }
    if mapping.is_empty() {
        return Ok(Vec::new());
    }
    let mut key = if current.is_null() {
        let parents: HashSet<_> = mapping.values().filter_map(|node| node["parent"].as_str()).collect();
        let mut leaves = mapping.keys().map(String::as_str).filter(|key| !parents.contains(key));
        let error = "The export does not identify a single selected conversation branch.";
        let leaf = leaves.next().ok_or(error)?;
        if leaves.next().is_some() {
            return Err(error.into());
        }
        leaf
    } else {
        current.as_str().filter(|key| mapping.contains_key(*key))
            .ok_or("The exported conversation branch is missing.")?
    };
    let mut seen = HashSet::new();
    let mut nodes = Vec::new();
    let missing = "The conversation branch has a missing parent.";
    loop {
        deadline_check(deadline)?;
        let node = mapping.get(key).ok_or(missing)?;
        if !seen.insert(key) {
            return Err("The conversation branch contains a cycle.".into());
        }
        if !node.is_object() {
            return Err("The conversation branch contains an invalid node.".into());
        }
        nodes.push(node);
        if node["parent"].is_null() {
            break;
        }
        key = node["parent"].as_str().ok_or(missing)?;
    }
    nodes.reverse();
    Ok(nodes)
}

// A byte limit alone still allows millions of tiny nested JSON values. Charge
// the array slots and object allocations before materializing the ordered map.
// Serde remains responsible for all syntax, number and string validation.
fn json_budget(text: &str, deadline: Instant) -> Result<(), String> {
    let mut string = false;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut cost = 0usize;
    for chunk in text.as_bytes().chunks(64 * 1024) {
        deadline_check(deadline)?;
        for &byte in chunk {
            if string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    string = false;
                }
                continue;
            }
            match byte {
                b'"' => string = true,
                b'[' | b'{' => {
                    depth += 1;
                    cost += if byte == b'{' { 4 } else { 2 };
                }
                b']' | b'}' => depth = depth.saturating_sub(1),
                b',' => cost += 1,
                _ => continue,
            }
            if depth > 64 || cost > 1_250_000 {
                return Err("The export is too complex to read. Choose a smaller export.".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod retained_omission_tests {
    use super::super::parse;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn retained_copy_counts_keep_unknown_and_count_new_omissions() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut row = json!({"format":"musebench-conversations","version":1,
            "conversations":[{"title":"copy", "retainedCopyOmissions":{
                "omittedMessages":null,"omittedBlocks":7}, "messages":[
                {"role":"user","text":"retained", "attachments":[{"name":"missing"}]}]}]});
        let read = |value: &serde_json::Value| parse(&serde_json::to_vec(value).unwrap(), "copy.json", deadline);
        let parsed = read(&row).unwrap();
        assert_eq!(parsed.conversations[0].retained_omissions, Some((None, Some(8))));
        row["conversations"][0]["retainedCopyOmissions"]["omittedBlocks"] = json!(9_007_199_254_740_992u64);
        assert!(read(&row).is_err());
        row["conversations"][0]["retainedCopyOmissions"] = json!({"omittedMessages": 1});
        assert!(read(&row).is_err());
    }
}
