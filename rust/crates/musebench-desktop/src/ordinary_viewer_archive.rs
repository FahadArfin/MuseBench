//! Read a ZIP32 OOXML snapshot without extracting paths or launching Office.
use super::Deadline;
use flate2::{Crc, read::DeflateDecoder};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "This Office archive is damaged or contains unsupported entries.";
const LIMIT: &str = "This Office archive exceeds the local preview limits.";
const ENTRY_LIMIT: usize = 24 * 1024 * 1024;
const TOTAL_LIMIT: usize = 128 * 1024 * 1024;

fn field(bytes: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    bytes
        .get(offset..offset.checked_add(size).ok_or(BAD)?)
        .ok_or(BAD)
}
fn u16_at(b: &[u8], p: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(field(b, p, 2)?.try_into().map_err(|_| BAD)?) as usize)
}
fn u32_at(b: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(field(b, p, 4)?.try_into().map_err(|_| BAD)?) as usize)
}
fn decode<R: Read>(
    mut reader: R,
    size: usize,
    expected_crc: usize,
    budget: &Deadline,
) -> Result<Vec<u8>> {
    let mut crc = Crc::new();
    let mut output = Vec::with_capacity(size.min(64 * 1024));
    let mut buf = [0; 32768];
    loop {
        budget.check()?;
        let n = reader.read(&mut buf).map_err(|_| BAD)?;
        if n == 0 {
            break;
        }
        if n > size - output.len() {
            return Err(BAD);
        }
        crc.update(&buf[..n]);
        output.extend_from_slice(&buf[..n]);
    }
    if output.len() != size || crc.sum() as usize != expected_crc {
        return Err(BAD);
    }
    Ok(output)
}
fn active_xml(bytes: &[u8]) -> bool {
    bytes
        .windows(9)
        .any(|b| b.eq_ignore_ascii_case(b"<!doctype"))
        || bytes
            .windows(8)
            .any(|b| b.eq_ignore_ascii_case(b"<!entity"))
        || bytes
            .windows(12)
            .any(|b| b.eq_ignore_ascii_case(b"macroenabled"))
}

// Do not keep arbitrary custom XML. Resolve only internal Word style and running
// text relationships, even when its ZIP entry precedes document.xml.rels.
fn word_related_targets(rels: &[u8]) -> Result<BTreeSet<String>> {
    const NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    let root = roxmltree::Document::parse_with_options(
        std::str::from_utf8(rels).map_err(|_| BAD)?,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 500_000,
            ..Default::default()
        },
    ).map_err(|_| BAD)?;
    let relationships = root.root_element();
    if !relationships.has_tag_name((NS, "Relationships")) { return Err(BAD); }
    let mut paths = BTreeSet::new();
    let mut has_styles = false;
    let mut ids = BTreeSet::new();
    for (i, link) in relationships.children().filter(|n| n.has_tag_name((NS, "Relationship"))).enumerate() {
        if i >= 4096 { return Err(LIMIT); }
        let id = link.attribute("Id").ok_or(BAD)?;
        if id.is_empty() || id.len() > 256 || !ids.insert(id) { return Err(BAD); }
        let Some((ns, kind)) = link.attribute("Type").and_then(|v| v.rsplit_once('/')) else { continue };
        if !matches!(ns, "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            | "http://purl.oclc.org/ooxml/officeDocument/relationships")
            || !matches!(kind, "styles" | "header" | "footer") { continue; }
        if link.attribute("TargetMode").is_some_and(|s| !s.eq_ignore_ascii_case("Internal")) {
            if kind=="styles" {return Err(BAD)}
            continue;
        }
        if kind=="styles" && std::mem::replace(&mut has_styles, true) {return Err(BAD)}
        let target = link.attribute("Target").ok_or(BAD)?;
        let local = target.strip_prefix("/word/").unwrap_or(target);
        if local.len() > 512 || !local.ends_with(".xml") || local.contains(['\\', ':', '%', '#', '?'])
            || local.chars().any(char::is_control)
            || local.split('/').any(|s| s.is_empty() || s.starts_with('.'))
        { return Err(BAD); }
        paths.insert(format!("word/{local}"));
    }
    Ok(paths)
}

pub(super) fn parts(
    bytes: &[u8],
    slides: bool,
    budget: &Deadline,
) -> Result<BTreeMap<String, Vec<u8>>> {
    collect(bytes, slides, budget, false)
}

pub(super) fn collect(
    bytes: &[u8],
    slides: bool,
    budget: &Deadline,
    include_notes: bool,
) -> Result<BTreeMap<String, Vec<u8>>> {
    collect_selected(bytes, slides, budget, include_notes, false)
}

// The read-only document viewer also includes this module.
#[allow(dead_code)]
pub(super) fn workbook(bytes: &[u8], budget: &Deadline) -> Result<BTreeMap<String, Vec<u8>>> {
    collect_selected(bytes, false, budget, false, true)
}

fn collect_selected(
    bytes: &[u8],
    slides: bool,
    budget: &Deadline,
    include_notes: bool,
    workbook: bool,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut names = BTreeSet::new();
    let mut sections = Vec::new();
    let mut selected = BTreeMap::new();
    let mut word_candidates = BTreeMap::new();
    let mut expanded = 0;
    let mut retained = 0;
    let mut media_bytes = 0;
    let mut file_count = 0;
    let end = bytes.len().checked_sub(22).ok_or(BAD)?;
    let eocd = (end.saturating_sub(65535)..=end)
        .rev()
        .find(|&p| {
            bytes[p..p + 4] == *b"PK\x05\x06"
                && u16_at(bytes, p + 20).is_ok_and(|n| p + 22 + n == bytes.len())
        })
        .ok_or(BAD)?;
    let count = u16_at(bytes, eocd + 10)?;
    let start = u32_at(bytes, eocd + 16)?;
    if count == 0
        || count > 10000
        || u32_at(bytes, eocd + 4)? != 0
        || u16_at(bytes, eocd + 8)? != count
        || start.checked_add(u32_at(bytes, eocd + 12)?) != Some(eocd)
    {
        return Err(BAD);
    }
    let mut p = start;
    for _ in 0..count {
        budget.check()?;
        if field(bytes, p, 4)? != b"PK\x01\x02" {
            return Err(BAD);
        }
        let flags = u16_at(bytes, p + 8)?;
        let method = u16_at(bytes, p + 10)?;
        let crc = u32_at(bytes, p + 16)?;
        let packed = u32_at(bytes, p + 20)?;
        let size = u32_at(bytes, p + 24)?;
        let name_len = u16_at(bytes, p + 28)?;
        let local = u32_at(bytes, p + 42)?;
        let attrs = u32_at(bytes, p + 38)?;
        let name = std::str::from_utf8(field(bytes, p + 46, name_len)?).map_err(|_| BAD)?;
        if u16_at(bytes, p + 34)? != 0
            || flags & !(0x0800 | 8 | 6) != 0
            || !matches!(method, 0 | 8)
            || (attrs >> 16) & 0xf000 == 0xa000
            || name.len() > 1000
            || name
                .chars()
                .any(|c| c.is_control() || c == '\\' || c == ':')
            || name
                .trim_end_matches('/')
                .split('/')
                .any(|c| matches!(c, "" | "." | ".."))
        {
            return Err(BAD);
        }
        if !name.ends_with('/') {
            file_count += 1;
            if file_count > 4000 { return Err(LIMIT); }
        }
        let folded = name.to_lowercase();
        if !names.insert(folded.clone())
            || ["vbaproject", "activex", "macro"]
                .iter()
                .any(|v| folded.contains(v))
        {
            return Err(BAD);
        }
        if size > ENTRY_LIMIT
            || size > packed.saturating_mul(250).max(1024 * 1024)
            || size > TOTAL_LIMIT - expanded
        {
            return Err(LIMIT);
        }
        expanded += size;
        if field(bytes, local, 4)? != b"PK\x03\x04"
            || u16_at(bytes, local + 6)? != flags
            || u16_at(bytes, local + 8)? != method
            || u16_at(bytes, local + 26)? != name_len
            || field(bytes, local + 30, name_len)? != name.as_bytes()
        {
            return Err(BAD);
        }
        let data = local + 30 + name_len + u16_at(bytes, local + 28)?;
        let stop = data
            .checked_add(packed)
            .filter(|n| *n <= start)
            .ok_or(BAD)?;
        let mut local_end = stop;
        if flags & 8 != 0 {
            let desc = stop + usize::from(field(bytes, stop, 4)? == b"PK\x07\x08") * 4;
            if u32_at(bytes, desc)? != crc
                || u32_at(bytes, desc + 4)? != packed
                || u32_at(bytes, desc + 8)? != size
            {
                return Err(BAD);
            }
            local_end = desc + 12;
        } else if u32_at(bytes, local + 14)? != crc
            || u32_at(bytes, local + 18)? != packed
            || u32_at(bytes, local + 22)? != size
        {
            return Err(BAD);
        }
        if local_end > start {
            return Err(BAD);
        }
        sections.push((local, local_end));
        let input = field(bytes, data, packed)?;
        let output = if method == 8 {
            let mut decoder = DeflateDecoder::new(input);
            let output = decode(&mut decoder, size, crc, budget)?;
            if decoder.total_in() as usize != packed {
                return Err(BAD);
            }
            output
        } else {
            if packed != size {
                return Err(BAD);
            }
            decode(Cursor::new(input), size, crc, budget)?
        };
        if folded.ends_with(".xml") || folded.ends_with(".rels") {
            if output.contains(&0) || active_xml(&output) {
                return Err(BAD);
            }
            let keep = name == "[Content_Types].xml"
                || if workbook {
                    matches!(name, "_rels/.rels" | "xl/workbook.xml" | "xl/_rels/workbook.xml.rels"
                        | "xl/sharedStrings.xml" | "xl/styles.xml")
                        || name.strip_prefix("xl/worksheets/").is_some_and(|leaf| {
                            !leaf.contains('/') && !leaf.starts_with('.') && leaf.ends_with(".xml")
                        })
                } else if slides {
                    include_notes && name.starts_with("ppt/notesSlides/") && name.ends_with(".xml")
                    || matches!(
                        name,
                        "ppt/presentation.xml" | "ppt/_rels/presentation.xml.rels" | "ppt/tableStyles.xml"
                    ) || include_notes && name.strip_prefix("ppt/diagrams/").is_some_and(|leaf| {
                        !leaf.contains('/') && !leaf.starts_with('.') && leaf.ends_with(".xml")
                    }) || name.strip_prefix("ppt/charts/").is_some_and(|leaf| {
                        !leaf.contains('/') && !leaf.starts_with('.') && leaf.ends_with(".xml")
                    }) || [
                        "ppt/slides/",
                        "ppt/slideLayouts/",
                        "ppt/slideMasters/",
                        "ppt/theme/",
                    ]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                        && (name.ends_with(".xml") || name.ends_with(".xml.rels"))
                } else {
                    matches!(name, "word/document.xml" | "word/_rels/document.xml.rels" | "word/styles.xml" | "word/numbering.xml" | "word/settings.xml" | "word/footnotes.xml" | "word/endnotes.xml")
                        || name.strip_prefix("word/charts/").is_some_and(|leaf| {
                            !leaf.contains('/') && leaf.starts_with("chart") && leaf.ends_with(".xml")
                        })
                        || name.strip_prefix("word/").is_some_and(|p| {
                            !p.contains('/')
                                && p.ends_with(".xml")
                                && (p.starts_with("header") || p.starts_with("footer"))
                        })
                };
            if keep {
                if output.len() > 32 * 1024 * 1024 - retained {
                    return Err(LIMIT);
                }
                retained += output.len();
                selected.insert(name.to_owned(), output);
            } else if !workbook && !slides && name.starts_with("word/") && name.ends_with(".xml") {
                // Keep offsets into the immutable, CRC-checked input only.
                word_candidates.insert(name, (input, method, size, crc));
            }
        } else if !workbook && name.strip_prefix(if slides {"ppt/media/"} else {"word/media/"})
            .is_some_and(|leaf|!leaf.is_empty() && !leaf.contains('/'))
            && ([".png", ".jpg", ".jpeg", ".webp"].iter().any(|ext| folded.ends_with(ext))
                || (!slides && [".gif", ".svg"].iter().any(|ext| folded.ends_with(ext))))
            && output.len() <= 8 * 1024 * 1024
            && output.len() <= 16 * 1024 * 1024 - media_bytes
        {
            media_bytes += output.len();
            selected.insert(name.to_owned(), output);
        }
        p += 46 + name_len + u16_at(bytes, p + 30)? + u16_at(bytes, p + 32)?;
        if p > eocd {
            return Err(BAD);
        }
    }
    sections.sort_unstable();
    if p != eocd || sections.windows(2).any(|v| v[0].1 > v[1].0) {
        return Err(BAD);
    }
    if !word_candidates.is_empty() {
        if let Some(rels) = selected.get("word/_rels/document.xml.rels") {
            budget.check()?;
            for path in word_related_targets(rels)? {
                if let Some(&(input, method, size, crc)) = word_candidates.get(path.as_str()) {
                    // Charge each distinct second decode against both limits.
                    if size > TOTAL_LIMIT - expanded || size > 32 * 1024 * 1024 - retained {
                        return Err(LIMIT);
                    }
                    expanded += size;
                    retained += size;
                    let related = if method == 8 {
                        decode(DeflateDecoder::new(input), size, crc, budget)?
                    } else {
                        decode(Cursor::new(input), size, crc, budget)?
                    };
                    selected.insert(path, related);
                }
            }
        }
    }
    Ok(selected)
}
