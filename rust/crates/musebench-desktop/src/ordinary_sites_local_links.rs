//! Conservative static links only. Ambiguous syntax disables all repairs in
//! that file, leaving the literal search results available for manual edits.
use std::{collections::{BTreeMap, BTreeSet}, ops::Range};

pub(super) struct Edit {
    pub(super) range: Range<usize>,
    pub(super) link: String,
    pub(super) target: String,
}

// Source paths are decoded bundle paths. Keep syntax with URL-significant
// characters outside this repair subset, even if the bundle admits them.
fn safe_source(path: &str) -> bool {
    !path.is_empty() && path.len() <= 1024 && path.split('/').all(|part|
        !part.is_empty() && part != "." && part != ".." && !part.chars().any(|c|
            c.is_control() || "\\:%?#<>\"|*".contains(c)))
}

// Decode one path component once. Encoded separators and percent signs
// can change interpretation. Encoded dot segments are rejected by safe_source
// after decoding, while dots inside a filename are safe to resolve.
fn decode_component(part: &str) -> Option<String> {
    let bytes=part.as_bytes(); let mut out=Vec::with_capacity(bytes.len()); let mut i=0;
    while i<bytes.len() {
        if bytes[i]==b'%' {
            let hex=std::str::from_utf8(bytes.get(i+1..i+3)?).ok()?;
            let byte=u8::from_str_radix(hex,16).ok()?;
            if matches!(byte,b'/'|b'\\'|b'%') {return None;}
            out.push(byte);i+=3;
        } else {
            if !(bytes[i].is_ascii_alphanumeric() || b"-._~".contains(&bytes[i])) {return None;}
            out.push(bytes[i]);i+=1;
        }
    }
    let value=String::from_utf8(out).ok()?;
    if !safe_source(&value) {return None;}
    Some(value)
}

// Resolve against the location of the referring file. Directory indexes,
// encoded traversal and paths above the bundle root remain manual review.
pub(super) fn resolve(from: &str, path: &str) -> Option<String> {
    if !safe_source(from) || path.is_empty() || path.len()>1024 || path.starts_with("//")
        || matches!(path.rsplit('/').next()?, "." | "..") {return None;}
    let mut resolved:Vec<String> = Vec::new();
    if !path.starts_with('/') {
        resolved.extend(from.split('/').map(str::to_owned));
        resolved.pop()?;
    }
    for part in path.strip_prefix('/').unwrap_or(path).split('/') {
        match part {
            "" => return None,
            "." => {},
            ".." => { resolved.pop()?; },
            _ => resolved.push(decode_component(part)?),
        }
    }
    (!resolved.is_empty()).then(||resolved.join("/"))
}

fn encode_component(component: &str) -> String {
    use std::fmt::Write as _;
    let mut result=String::new();
    for byte in component.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {result.push(char::from(byte));}
        else {let _=write!(result,"%{byte:02X}");}
    }
    result
}

fn relative(from: &str, to: &str, path: &str) -> Option<String> {
    if !safe_source(from) || !safe_source(to) {return None;}
    let target=to.split('/').collect::<Vec<_>>();
    if path.starts_with('/') { return Some(format!("/{}",target.iter().map(|part|encode_component(part)).collect::<Vec<_>>().join("/"))); }
    let mut base = from.split('/').collect::<Vec<_>>();
    base.pop()?;
    let shared = base.iter().zip(&target[..target.len()-1]).take_while(|(a,b)| a == b).count();
    let mut result = "../".repeat(base.len()-shared);
    if result.is_empty() && path.starts_with("./") { result.push_str("./"); }
    result.push_str(&target[shared..].iter().map(|part|encode_component(part)).collect::<Vec<_>>().join("/"));
    Some(result)
}

// Preview serves a slashless path as a file first, then as a directory
// index; a trailing slash selects only the index. Use the sealed inventory,
// and only treat an existing index as an alias of the file under review.
fn index_alias(from: &str, path: &str, old: &str, paths: &BTreeSet<&str>) -> Option<String> {
    if !old.ends_with("/index.html") || !paths.contains(old) { return None; }
    let directory_only=path.ends_with('/');
    let stem=if directory_only {path.strip_suffix('/')?} else {path};
    let candidate=resolve(from,stem)?;
    if !directory_only && paths.contains(candidate.as_str()) {return None;}
    let index=format!("{candidate}/index.html");
    (index==old).then_some(index)
}

// Resolve directory aliases against the sealed inventory when moving folders.
fn inventory_target(from: &str, path: &str, paths: &BTreeSet<&str>) -> Option<String> {
    let directory_only = path.ends_with('/');
    let stem = if directory_only { path.strip_suffix('/')? } else { path };
    let candidate = resolve(from, stem)?;
    if !directory_only && paths.contains(candidate.as_str()) { return Some(candidate); }
    let index = format!("{candidate}/index.html");
    if paths.contains(index.as_str()) { Some(index) }
    else if directory_only { None } else { Some(candidate) }
}

struct Scan<'a> {
    text: &'a str,
    from: &'a str,
    old: &'a str,
    new: &'a str,
    paths: &'a BTreeSet<&'a str>,
    moves: Option<&'a BTreeMap<String, String>>,
    folder: bool,
    edits: Vec<Edit>,
    unresolved_local: bool,
}

impl Scan<'_> {
    fn consider(&mut self, range: Range<usize>) -> Option<()> {
        let value = self.text.get(range.clone())?;
        let path = value.split(['?', '#']).next()?;
        // A nested index can be reached as both /folder and /folder/.
        // Relative links have different bases in those views unless an exact
        // same-named file shadows the slashless directory route. Never offer
        // a repair when those two resolutions cannot be proven identical.
        if (self.moves.is_none() || self.folder) && !path.is_empty() && !path.starts_with('/') && !path.contains(':') {
            if let Some(alias)=self.from.strip_suffix("/index.html")
                .filter(|alias| !alias.is_empty() && !self.paths.contains(*alias)) {
                let directory=index_alias(self.from,path,self.old,self.paths).or_else(||resolve(self.from,path));
                let slashless=index_alias(alias,path,self.old,self.paths).or_else(||resolve(alias,path));
                if directory.is_none() || directory != slashless {return None;}
            }
        }
        let original = if self.moves.is_none() {
            index_alias(self.from,path,self.old,self.paths).or_else(||resolve(self.from,path))
        } else if self.folder { inventory_target(self.from,path,self.paths) } else {resolve(self.from,path)};
        let Some(original) = original else {
            // An ambiguous or unsupported quoted path can point to a
            // sibling asset. Retain a manual warning even when that URL is
            // the only reference and contains no literal folder name.
            if !path.is_empty() && !path.contains(':') && !path.starts_with("//") {
                // Unsupported local syntax may name the moved asset. Do not
                // silently omit it even when another link is repairable.
                return None;
            }
            return Some(());
        };
        let moved_source=self.folder && self.moves.is_some_and(|moves|moves.contains_key(self.from));
        let moving = self.moves.is_none() && self.from == self.old;
        let base = if moved_source { self.moves?.get(self.from)?.as_str() }
            else if moving {self.new} else {self.from};
        let target = if self.folder {
            if !self.paths.contains(original.as_str()) {return Some(());}
            let mapped=self.moves?.get(&original);
            if !moved_source && mapped.is_none() {return Some(());}
            mapped.map_or(original.as_str(),String::as_str)
        } else if let Some(moves) = self.moves {
            let Some(target) = moves.get(&original) else { return Some(()); };
            target.as_str()
        } else if original == self.old {
            self.new
        } else if moving && !path.starts_with('/') && self.paths.contains(original.as_str()) {
            original.as_str()
        } else {
            return Some(());
        };
        // Moving an index can expose a new slashless directory route even
        // when the original slashless route was shadowed by a same-named file.
        // Check the destination spelling as well before treating either an
        // unchanged or rewritten relative link as safe.
        let destination_agrees = |link: &str| {
            if !moved_source || link.starts_with('/') { return true; }
            let Some(alias) = base.strip_suffix("/index.html").filter(|s| !s.is_empty()) else { return true; };
            let Some(moves) = self.moves else { return false; };
            let shadowed = moves.values().any(|destination| destination == alias)
                || (self.paths.contains(alias) && !moves.contains_key(alias));
            shadowed || resolve(alias, link).as_deref() == Some(target)
        };
        if resolve(base,path).as_deref() == Some(target) {
            return destination_agrees(path).then_some(());
        }
        let link = relative(base,target,path)?;
        if self.edits.len() >= 32 || resolve(base,&link).as_deref() != Some(target)
            || !destination_agrees(&link) { return None; }
        // Only the path span changes. Keep the original quoting, query,
        // fragment and every unrelated byte, including an initial UTF-8 BOM.
        self.edits.push(Edit {
            range:range.start..range.start+path.len(),link,target:target.to_owned(),
        });
        Some(())
    }
}

fn spaces(bytes: &[u8], at: &mut usize) {
    while bytes.get(*at).is_some_and(u8::is_ascii_whitespace) { *at += 1; }
}

fn quoted(bytes: &[u8], at: &mut usize) -> Option<Range<usize>> {
    let quote = *bytes.get(*at)?;
    if !matches!(quote, b'"' | b'\'') { return None; }
    let start = *at + 1;
    let end = start + bytes[start..].iter().position(|b| *b == quote)?;
    *at = end + 1;
    Some(start..end)
}

fn css_string(bytes: &[u8], at: &mut usize) -> Option<Range<usize>> {
    let range = quoted(bytes,at)?;
    if bytes[range.clone()].iter().any(|b| matches!(*b,b'\n' | b'\r')) { return None; }
    Some(range)
}

fn word(text: &str, at: &mut usize) -> Option<String> {
    let start = *at;
    while text.as_bytes().get(*at).is_some_and(|b| b.is_ascii_alphanumeric() || b"-:_".contains(b)) {
        *at += 1;
    }
    (*at > start).then(|| text[start..*at].to_ascii_lowercase())
}

fn attribute(tag: &str, name: &str) -> bool {
    match name {
        "href" => matches!(tag, "a" | "area" | "link"),
        "src" => matches!(tag, "img" | "script" | "iframe" | "source" | "audio" | "video" | "track" | "input"),
        "poster" => tag == "video",
        _ => false,
    }
}

impl Scan<'_> {
    // Only handle unambiguous local candidates. In srcset a comma can be
    // part of a URL, including a data URL. Validate the entire list before
    // recording any change and preserve its spacing and descriptors.
    fn source_set(&mut self, range: Range<usize>) -> Option<()> {
        let value = self.text.get(range.clone())?;
        if value.len() > 64 * 1024 || !value.bytes().all(|b| b.is_ascii_alphanumeric()
            || b"/-._~?#=, ".contains(&b) || b.is_ascii_whitespace()) {
            return None;
        }
        let mut urls = Vec::new();
        let mut kind = None;
        let mut offset = range.start;
        let mut candidates = value.split(',').peekable();
        while let Some(candidate) = candidates.next() {
            let mut fields = candidate.split_ascii_whitespace();
            let Some(url) = fields.next() else { return None; };
            if urls.len() >= 32 || url.starts_with("//") { return None; }
            let descriptor = fields.next();
            if fields.next().is_some() || descriptor.is_none() && candidates.peek()
                .is_some_and(|next| !next.as_bytes().first().is_some_and(u8::is_ascii_whitespace)) {
                return None;
            }
            let descriptor = descriptor.unwrap_or("1x");
            let unit = if let Some(width) = descriptor.strip_suffix('w') {
                if !width.parse::<u32>().is_ok_and(|w| w > 0) { return None; }
                'w'
            } else if let Some(scale) = descriptor.strip_suffix('x') {
                if !scale.parse::<f64>().is_ok_and(|x| x.is_finite() && x > 0.0) { return None; }
                'x'
            } else {
                return None;
            };
            if kind.replace(unit).is_some_and(|last| last != unit) { return None; }
            let start = offset + candidate.find(url)?;
            urls.push(start..start + url.len());
            offset += candidate.len() + 1;
        }
        for url in urls {
            self.consider(url)?;
        }
        Some(())
    }

    fn html(&mut self) -> Option<()> {
        let text = self.text;
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(offset) = text[at..].find('<') {
            at += offset + 1;
            if text[at..].starts_with("!--") {
                let start = at + 3;
                let end = start + text[start..].find("-->")?;
                if text[start..end].contains("--") || text[start..].starts_with('>')
                    || text[start..].starts_with("->") { return None; }
                at = end + 3;
                continue;
            }
            if bytes.get(at..at+8).is_some_and(|s|s.eq_ignore_ascii_case(b"!doctype")) {
                let end = at + text[at..].find('>')?;
                if !text[at+8..end].trim().eq_ignore_ascii_case("html") { return None; }
                at = end+1;
                continue;
            }
            let closing = bytes.get(at) == Some(&b'/');
            if closing { at += 1; }
            let tag = word(text,&mut at)?;
            if closing {
                spaces(bytes,&mut at);
                if *bytes.get(at)? != b'>' { return None; }
                at += 1;
                continue;
            }
            if matches!(tag.as_str(),"base" | "template" | "svg" | "math" | "noscript" | "plaintext"
                | "xmp" | "noembed" | "noframes" | "listing") { return None; }
            let mut seen = std::collections::HashSet::new();
            loop {
                let separator = at;
                spaces(bytes,&mut at);
                if text[at..].starts_with("/>") { at += 2; break; }
                if *bytes.get(at)? == b'>' { at += 1; break; }
                if separator == at { return None; }
                let name = word(text,&mut at)?;
                if name == "xml:base" || seen.len() >= 128 || !seen.insert(name.clone()) { return None; }
                let after_name = at;
                spaces(bytes,&mut at);
                if *bytes.get(at)? != b'=' { at = after_name; continue; }
                at += 1;
                spaces(bytes,&mut at);
                if matches!(*bytes.get(at)?, b'\'' | b'"') {
                    let value = quoted(bytes,&mut at)?;
                    if text[value.clone()].contains('<') { return None; }
                    if tag == "style" && name == "type" && !text[value.clone()].is_empty()
                        && !text[value.clone()].eq_ignore_ascii_case("text/css") { return None; }
                    if attribute(&tag,&name) {
                        self.consider(value)?;
                    } else if matches!((tag.as_str(), name.as_str()),
                        ("img" | "source", "srcset") | ("link", "imagesrcset")) {
                        self.source_set(value)?;
                    } else if name == "style" {
                        self.embedded_css(value,false)?;
                    }
                } else {
                    if tag == "style" && name == "type" { return None; }
                    // Unquoted link-bearing attributes are outside the subset
                    // we can safely rewrite. Surface them for manual review.
                    if attribute(&tag, &name) || name == "style" || matches!((tag.as_str(), name.as_str()),
                        ("img" | "source", "srcset") | ("link", "imagesrcset")) { return None; }
                    let start = at;
                    while bytes.get(at).is_some_and(|b| !b.is_ascii_whitespace() && *b != b'>') {
                        if b"<'\"=".contains(&bytes[at]) { return None; }
                        at += 1;
                    }
                    if start == at { return None; }
                }
            }
            if matches!(tag.as_str(),"script" | "style" | "textarea" | "title" | "iframe") {
                let body = at;
                at += text[at..].find('<')?;
                let end = at;
                let close = format!("</{tag}");
                if !bytes.get(at..at+close.len())?.eq_ignore_ascii_case(close.as_bytes()) { return None; }
                at += close.len();
                spaces(bytes,&mut at);
                if *bytes.get(at)? != b'>' { return None; }
                if tag == "style" { self.embedded_css(body..end,true)?; }
                at += 1;
            }
        }
        Some(())
    }

    fn embedded_css(&mut self, range: Range<usize>, stylesheet: bool) -> Option<()> {
        let text = self.text.get(range.clone())?;
        // Attribute entities can turn into quotes or delimiters before CSS
        // is parsed. Do not guess at their decoded byte offsets.
        if !stylesheet && text.contains('&') { return None; }
        let mut child = Scan {
            text, from:self.from, old:self.old, new:self.new, paths:self.paths, moves:self.moves, folder:self.folder, edits:Vec::new(),
            unresolved_local:false,
        };
        child.css(stylesheet)?;
        self.unresolved_local |= child.unresolved_local;
        if self.edits.len() + child.edits.len() > 32 { return None; }
        for mut edit in child.edits {
            edit.range.start += range.start;
            edit.range.end += range.start;
            self.edits.push(edit);
        }
        Some(())
    }

    fn css(&mut self, stylesheet: bool) -> Option<()> {
        let text = self.text;
        if text.contains('\\') { return None; }
        let bytes = text.as_bytes();
        let first = if text.starts_with('\u{feff}') { 3 } else { 0 };
        let mut at = first;
        while at < bytes.len() {
            if bytes[at..].starts_with(b"/*") {
                let start = at + 2;
                at = start + text[start..].find("*/")? + 2;
                continue;
            }
            if matches!(bytes[at], b'\'' | b'"') {
                css_string(bytes,&mut at)?;
                continue;
            }
            let boundary = at == first || !(bytes[at-1].is_ascii_alphanumeric() ||
                b"_-#@".contains(&bytes[at-1]) || !bytes[at-1].is_ascii());
            if boundary && bytes.get(at..at+10).is_some_and(|s|s.eq_ignore_ascii_case(b"@namespace")) {
                return None;
            }
            if stylesheet && boundary && bytes.get(at..at+7).is_some_and(|s| s.eq_ignore_ascii_case(b"@import"))
                && bytes.get(at+7).is_some_and(|b|b.is_ascii_whitespace() || matches!(*b,b'\'' | b'"'))
            {
                at += 7;
                spaces(bytes,&mut at);
                if matches!(bytes.get(at).copied(),Some(b'"' | b'\'')) {
                    self.consider(css_string(bytes,&mut at)?)?;
                }
                continue;
            }
            if boundary && bytes.get(at..at+4).is_some_and(|s| s.eq_ignore_ascii_case(b"url(")) {
                at += 4;
                spaces(bytes,&mut at);
                let value = if matches!(*bytes.get(at)?,b'\'' | b'"') {
                    css_string(bytes,&mut at)?
                } else {
                    let start = at;
                    while bytes.get(at).is_some_and(|b| !b.is_ascii_whitespace() && *b != b')') {
                        if b"('\"".contains(&bytes[at]) { return None; }
                        at += 1;
                    }
                    start..at
                };
                spaces(bytes,&mut at);
                if *bytes.get(at)? != b')' { return None; }
                at += 1;
                self.consider(value)?;
                continue;
            }
            at += 1;
        }
        Some(())
    }
}

pub(super) fn find(
    text: &str, from: &str, old: &str, new: &str, paths: &BTreeSet<&str>,
    moves: Option<&BTreeMap<String, String>>,
) -> Option<Vec<Edit>> {
    find_impl(text,from,old,new,paths,moves,false)
}
pub(super) fn find_folder(
    text:&str, from:&str, old:&str, new:&str, paths:&BTreeSet<&str>, moves:&BTreeMap<String,String>,
)->Option<Vec<Edit>> {
    find_impl(text,from,old,new,paths,Some(moves),true)
}
fn find_impl(
    text:&str, from:&str, old:&str, new:&str, paths:&BTreeSet<&str>,
    moves:Option<&BTreeMap<String,String>>, folder:bool,
)->Option<Vec<Edit>> {
    // An anchor need not occur in a link. A spaced or non-ASCII anchor
    // filename must not suppress repairs for its plain-path siblings.
    if (moves.is_none() && !safe_source(old)) || !safe_source(new) || !safe_source(from) || text.contains("{{") || text.contains("<%")
        || text.contains("${")
    {
        return None;
    }
    let mut scan = Scan { text,from,old,new,paths,moves,folder,edits:Vec::new(),unresolved_local:false };
    match from.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "html" | "htm" => scan.html()?,
        "css" => scan.css(true)?,
        _ => return None,
    }
    if scan.unresolved_local && scan.edits.is_empty() { return None; }
    Some(scan.edits)
}

#[cfg(test)]
mod encoded_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn rename_index_reviews_directory_aliases_without_overriding_real_files() {
        let paths=BTreeSet::from(["index.html", "guide/index.html"]);
        let text="<a href=\"guide/?from=home#part\">slash</a><a href=\"guide\">plain</a>";
        let edits=find(text,"index.html","guide/index.html","guide/new.html",&paths,None).unwrap();
        assert_eq!(edits.len(),2);
        assert_eq!(&text[edits[0].range.clone()],"guide/");
        assert_eq!(edits[0].link,"guide/new.html");
        assert_eq!(edits[1].link,"guide/new.html");
        let mut updated=text.to_owned();
        for edit in edits.iter().rev() {updated.replace_range(edit.range.clone(),&edit.link);}
        assert_eq!(updated,"<a href=\"guide/new.html?from=home#part\">slash</a><a href=\"guide/new.html\">plain</a>");
        let with_file=BTreeSet::from(["index.html", "guide", "guide/index.html"]);
        let edits=find(text,"index.html","guide/index.html","guide/new.html",&with_file,None).unwrap();
        assert_eq!(edits.len(),1);
        assert_eq!(&text[edits[0].range.clone()],"guide/");
        assert!(index_alias("index.html","../guide/","guide/index.html",&paths).is_none());
        assert!(index_alias("index.html","guide%2F","guide/index.html",&paths).is_none());
    }

    #[::core::prelude::v1::test]
    fn nested_index_ambiguous_relative_paths_are_manual_and_absolute_self_alias_is_repaired() {
        let paths=BTreeSet::from(["index.html", "guide/index.html", "guide/logo.png", "logo.png"]);
        let relative="<img src='logo.png'><a href='/guide/'>self</a>";
        assert!(find(relative,"guide/index.html","guide/index.html","guide/new.html",&paths,None).is_none());
        // The same ambiguity applies to an unchanged nested index referring
        // to another moved file: never assume which served base the user used.
        assert!(find("<img src='logo.png'>","guide/index.html","guide/logo.png","guide/new.png",&paths,None).is_none());
        let absolute="<a href='/guide/?x=1#top'>self</a>";
        let edits=find(absolute,"guide/index.html","guide/index.html","guide/new.html",&paths,None).unwrap();
        assert_eq!(edits.len(),1);
        assert_eq!(&absolute[edits[0].range.clone()],"/guide/");
        assert_eq!(edits[0].link,"/guide/new.html");
        let mut updated=absolute.to_owned();updated.replace_range(edits[0].range.clone(),&edits[0].link);
        assert_eq!(updated,"<a href='/guide/new.html?x=1#top'>self</a>");
        let shadowed=BTreeSet::from(["guide", "guide/index.html", "guide/logo.png"]);
        assert!(find("<img src='logo.png'>","guide/index.html","guide/logo.png","guide/new.png",&shadowed,None).is_some());
    }

    #[::core::prelude::v1::test]
    fn encoded_repair_preserves_suffix_and_rejects_ambiguous_encodings() {
        let paths=BTreeSet::from(["index.html", "images/Café logo.png"]);
        let text="<img src=\"images/Caf%c3%A9%20logo.png?v=1#mark\">";
        let edits=find(text,"index.html","images/Café logo.png","images/New logo.png",&paths,None).unwrap();
        assert_eq!(edits.len(),1);
        let edit=&edits[0];
        assert_eq!(&text[edit.range.clone()],"images/Caf%c3%A9%20logo.png");
        assert_eq!(edit.link,"images/New%20logo.png");
        let mut updated=text.to_owned();updated.replace_range(edit.range.clone(),&edit.link);
        assert_eq!(updated,"<img src=\"images/New%20logo.png?v=1#mark\">");
        for path in ["a%2fb", "a%5Cb", "%2e%2e/x", ".%2E/x", "%2e/x", "a%252Fb", "a%00", "bad%"] {
            assert!(resolve("index.html",path).is_none(),"{path}");
        }
        assert_eq!(resolve("pages/index.html","../images/Caf%C3%A9%20logo.png").as_deref(),Some("images/Café logo.png"));
    }
}

#[cfg(test)]
mod folder_alias_tests {
    use super::*;
    #[test]
    fn moved_folder_repairs_directory_aliases_and_preserves_suffix() {
        let paths = BTreeSet::from(["index.html", "guide/index.html"]);
        let moves = BTreeMap::from([("guide/index.html".to_owned(), "docs/index.html".to_owned())]);
        let text = r#"<a href="/guide/?v=1#top">guide</a>"#;
        let edits = find_folder(text, "index.html", "guide/index.html", "docs/index.html", &paths, &moves).unwrap();
        assert_eq!(edits.len(), 1);
        let mut updated = text.to_owned();
        updated.replace_range(edits[0].range.clone(), &edits[0].link);
        assert_eq!(updated, r#"<a href="/docs/index.html?v=1#top">guide</a>"#);
        let shadowed = BTreeSet::from(["index.html", "guide", "guide/index.html"]);
        assert!(find_folder(r#"<a href="/guide">x</a>"#, "index.html", "guide/index.html", "docs/index.html", &shadowed, &moves).unwrap().is_empty());
    }
}

#[cfg(test)]
mod skipped_candidate_tests {
    use super::*;
    #[test]
    fn ambiguous_candidates_require_manual_review() {
        let paths = BTreeSet::from(["index.html", "old.png"]);
        for text in [
            r#"<img srcset="old.png,old.png">"#,
            r#"<img srcset="old%2Epng 1x">"#,
            r#"<img srcset="old.png 1x, next.png 2w">"#,
            r#"<div style="background:url(&quot;old.png&quot;)"></div>"#,
            r#"<div style="background:url(old\.png)"></div>"#,
        ] {
            assert!(find(text, "index.html", "old.png", "new.png", &paths, None).is_none(), "{text}");
        }
        let encoded = r#"<img src="old%2Epng?v=1#top">"#;
        let edits = find(encoded, "index.html", "old.png", "new.png", &paths, None).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(&encoded[edits[0].range.clone()], "old%2Epng");
        assert_eq!(edits[0].link, "new.png");
        // Encoded dot segments still undergo browser path normalization.
        for path in ["%2e/old.png", ".%2e/old.png", "%2e%2e/old.png"] {
            let html = format!(r#"<img src="{path}">"#);
            assert!(find(&html, "index.html", "old.png", "new.png", &paths, None).is_none());
        }
        // Entity decoding and CSS escapes can change token boundaries.
        for html in [r#"<img src="old&#46;png">"#,
            r#"<div style="background:url(old\2e png)"></div>"#,
            r#"<img srcset="old%2Epng 1x, old.png 2x">"#] {
            assert!(find(html, "index.html", "old.png", "new.png", &paths, None).is_none());
        }
        let text = r#"<img srcset="old.png 1x, old.png 2x">"#;
        assert_eq!(find(text, "index.html", "old.png", "new.png", &paths, None).unwrap().len(), 2);
    }
}

#[cfg(test)]
mod moved_index_ambiguity_tests {
    use super::*;
    #[test]
    fn moved_index_requires_agreement_at_new_unshadowed_alias() {
        let paths = BTreeSet::from(["guide", "guide/index.html", "guide/logo.png"]);
        let moves = BTreeMap::from([
            ("guide/index.html".to_owned(), "docs/index.html".to_owned()),
            ("guide/logo.png".to_owned(), "docs/logo.png".to_owned()),
        ]);
        assert!(find_folder("<img src='logo.png'>", "guide/index.html", "guide/index.html", "docs/index.html", &paths, &moves).is_none());
    }

    #[test]
    fn moved_index_relative_links_require_agreement_between_entry_urls() {
        let paths = BTreeSet::from(["guide/index.html", "guide/logo.png", "logo.png"]);
        let moves = BTreeMap::from([("guide/index.html".to_owned(), "docs/index.html".to_owned()),
            ("guide/logo.png".to_owned(), "docs/logo.png".to_owned())]);
        assert!(find_folder("<img src='logo.png'>", "guide/index.html", "guide/index.html", "docs/index.html", &paths, &moves).is_none());
        let absolute = "<img src='/guide/logo.png?x=1#top'>";
        let edits = find_folder(absolute, "guide/index.html", "guide/index.html", "docs/index.html", &paths, &moves).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].link, "/docs/logo.png");
        assert_eq!(&absolute[edits[0].range.clone()], "/guide/logo.png");
    }
}

#[cfg(test)]
mod unquoted_candidate_tests {
    use super::*;
    #[test]
    fn unquoted_link_attributes_require_manual_review() {
        let paths = BTreeSet::from(["index.html", "old.png"]);
        for text in ["<img src=old.png>", "<img srcset=old.png>",
            "<div style=background:url(old.png)></div>"] {
            assert!(find(text, "index.html", "old.png", "new.png", &paths, None).is_none(), "{text}");
        }
        assert!(find("<div class=example></div>", "index.html", "old.png", "new.png", &paths, None).is_some());
    }
}
