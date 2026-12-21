//! Local source editing through an exact, owner-bound managed file review.
use super::*;
use super::super::composer::input::InputKeys;
use gpui_kit::component::input::{Input, InputState, InputEvent, Textarea, TextareaState};
use musebench_platform::ordinary_profile::{
    OrdinarySavedReports, ProjectTextEdit, ProjectTextSaveReview,
};

// Textarea selection offsets are UTF-8 byte offsets. Limit synchronous scans.
const LITERAL_SCAN_LIMIT: usize = 1024 * 1024;
// Accepted matches do not overlap. A rejected whole-word candidate can
// overlap the next candidate, so retain the KMP suffix only on rejection.
// The folded strings preserve UTF-8 byte positions. Scan and prefix work are linear.
fn literal_ranges<'a>(text: &'a str, haystack: &'a str, needle: &'a str, whole_word: bool)
    -> impl Iterator<Item=std::ops::Range<usize>> + 'a {
    let pattern=needle.as_bytes();
    let mut prefix=vec![0usize;pattern.len()];
    let mut matched=0usize;
    for i in 1..pattern.len() {
        while matched>0 && pattern[i]!=pattern[matched] {matched=prefix[matched-1];}
        if pattern[i]==pattern[matched] {matched+=1;}
        prefix[i]=matched;
    }
    let mut offset=0usize;
    matched=0;
    std::iter::from_fn(move || {
        while !pattern.is_empty() && offset<haystack.len() {
            let byte=haystack.as_bytes()[offset];
            while matched>0 && byte!=pattern[matched] {matched=prefix[matched-1];}
            if byte==pattern[matched] {matched+=1;}
            offset+=1;
            if matched==pattern.len() {
                let range=offset-pattern.len()..offset;
                let word=|c:char|c.is_alphanumeric() || c=='_';
                if whole_word && (text[..range.start].chars().next_back().is_some_and(word)
                    || text[range.end..].chars().next().is_some_and(word)) {
                    matched=prefix[matched-1];
                } else {
                    matched=0;
                    return Some(range);
                }
            }
        }
        None
    })
}
fn literal_matches(text: &str, selection: std::ops::Range<usize>, next: bool, insensitive: bool, whole_word: bool) -> Option<(Option<std::ops::Range<usize>>, Option<usize>, usize)> {
    if text.len() > LITERAL_SCAN_LIMIT { return None; }
    let needle = text.get(selection.clone())?;
    if needle.is_empty() { return None; }
    if selection.start==0 && selection.end==text.len() {return Some((None,Some(1),1));}
    // ASCII folding preserves both UTF-8 validity and every byte offset.
    let folded_text = insensitive.then(|| text.to_ascii_lowercase());
    let folded_needle = insensitive.then(|| needle.to_ascii_lowercase());
    let haystack = folded_text.as_deref().unwrap_or(text);
    let needle = folded_needle.as_deref().unwrap_or(needle);
    let mut first = None;
    let mut last = None;
    let mut previous = None;
    let mut following = None;
    let mut ordinal = None;
    let mut total = 0;
    // Without word-boundary rejection, std's non-overlapping matcher does
    // not need a prefix array proportional to a large selected literal.
    let ranges: Box<dyn Iterator<Item=std::ops::Range<usize>> + '_> = if whole_word {
        Box::new(literal_ranges(text, haystack, needle, true))
    } else {
        Box::new(haystack.match_indices(needle).map(|(start,_)|start..start+needle.len()))
    };
    for range in ranges {
        let start=range.start;
        total += 1;
        if range == selection { ordinal = Some(total); }
        if start >= selection.end && following.is_none() { following = Some(range.clone()); }
        if range.end <= selection.start { previous = Some(range.clone()); }
        if first.is_none() { first = Some(range.clone()); }
        last = Some(range);
    }
    let target = if next { following.or_else(|| first.filter(|r| r.end <= selection.start)) }
        else { previous.or_else(|| last.filter(|r| r.start >= selection.end)) };
    Some((target, ordinal, total))
}
// Restrict Find focus shortcuts to the draft and its own search input.
fn project_find_focus(key:&str, control:bool, shift:bool, alt:bool, platform:bool,
    draft_focused:bool, search_focused:bool) -> Option<bool> {
    if shift || alt || platform { return None; }
    if key == "f" && control && draft_focused { Some(true) }
    else if key == "escape" && !control && search_focused { Some(false) }
    else { None }
}

#[derive(Clone, PartialEq, Eq)]
struct LiteralStatusKey {
    draft:[u8;32], selection:std::ops::Range<usize>, insensitive:bool, whole_word:bool,
}
#[derive(Default)]
struct LiteralStatusCache { key:Option<LiteralStatusKey>, value:String }
impl LiteralStatusCache {
    fn status(&mut self, text:&str, key:LiteralStatusKey) -> String {
        if self.key.as_ref()==Some(&key) {return self.value.clone();}
        self.value=if text.len()>LITERAL_SCAN_LIMIT {"Literal navigation is limited to 1 MiB".to_owned()}
            else {match literal_matches(text,key.selection.clone(),true,key.insensitive,key.whole_word) {
                Some((_,Some(ordinal),total)) => format!("{} match {ordinal} of {total}", if key.insensitive {"ASCII-insensitive"} else {"Case-sensitive"}),
                Some((_,None,total)) => format!("Selection overlaps matches; {total} non-overlapping matches"),
                None => "Select text to navigate literal matches".to_owned(),
            }};
        self.key=Some(key); self.value.clone()
    }
}

// Count the same non-overlapping literal matches used by typed navigation and
// reviewed replace-all. The cache keeps repeated renders from rescanning.
#[derive(Clone, PartialEq, Eq)]
struct TypedStatusKey {
    draft:[u8;32], query:String, selection:std::ops::Range<usize>, insensitive:bool, whole_word:bool,
}
#[derive(Default)]
struct TypedStatusCache { key:Option<TypedStatusKey>, value:String }
impl TypedStatusCache {
    fn status(&mut self,text:&str,key:TypedStatusKey)->String {
        if self.key.as_ref()==Some(&key) {return self.value.clone();}
        self.value=if key.query.is_empty() {"Enter a literal to count typed matches.".into()}
        else if text.len()>LITERAL_SCAN_LIMIT || key.query.len()>4096 || text.get(key.selection.clone()).is_none() {
            "Typed search is limited to a 1 MiB draft and a 4 KiB query.".into()
        } else {
            let folded_text=key.insensitive.then(||text.to_ascii_lowercase());
            let folded_query=key.insensitive.then(||key.query.to_ascii_lowercase());
            let haystack=folded_text.as_deref().unwrap_or(text);
            let needle=folded_query.as_deref().unwrap_or(&key.query);
            let mut total=0usize; let mut selected=None;
            for range in literal_ranges(text,haystack,needle,key.whole_word) {
                total+=1;
                if range==key.selection {selected=Some(total);}
            }
            match selected {
                Some(ordinal)=>format!("Typed match {ordinal} of {total}"),
                None=>format!("{total} non-overlapping typed matches"),
            }
        };
        self.key=Some(key);self.value.clone()
    }
}

fn adjacent_literal(text: &str, selection: std::ops::Range<usize>, next: bool, insensitive: bool, whole_word: bool) -> Option<std::ops::Range<usize>> {
    literal_matches(text, selection, next, insensitive, whole_word)?.0
}

// Build an entire proposed draft under a fixed bound before enabling review.
fn replace_literal_all(text: &str, selection: std::ops::Range<usize>, replacement: &str, insensitive: bool, whole_word: bool) -> Option<(String, usize, usize, usize)> {
    replace_pattern_all(text, text.get(selection)?, replacement, insensitive, whole_word)
}

fn replace_typed_literal_all(text: &str, needle: &str, replacement: &str, insensitive: bool, whole_word: bool) -> Option<(String, usize, usize, usize)> {
    if needle.len() > 4096 { return None; }
    replace_pattern_all(text, needle, replacement, insensitive, whole_word)
}

fn replace_pattern_all(text: &str, needle: &str, replacement: &str, insensitive: bool, whole_word: bool) -> Option<(String, usize, usize, usize)> {
    if text.len() > LITERAL_SCAN_LIMIT || needle.is_empty() || replacement.len() > 4096 { return None; }
    let folded_text = insensitive.then(|| text.to_ascii_lowercase());
    let folded_needle = insensitive.then(|| needle.to_ascii_lowercase());
    let haystack = folded_text.as_deref().unwrap_or(text);
    let pattern = folded_needle.as_deref().unwrap_or(needle);
    let mut output = String::new();
    let mut end = 0;
    let mut count = 0usize;
    let mut first = None;
    let mut last = 0usize;
    for range in literal_ranges(text, haystack, pattern, whole_word) {
        let start=range.start;
        let stop=range.end;
        let size = output.len().checked_add(start - end)?.checked_add(replacement.len())?;
        if size > LITERAL_SCAN_LIMIT { return None; }
        output.push_str(&text[end..start]); output.push_str(replacement);
        if first.is_none() { first=Some(start); }
        last=start;
        end = stop; count += 1;
    }
    if count == 0 || output.len().checked_add(text.len() - end)? > LITERAL_SCAN_LIMIT { return None; }
    output.push_str(&text[end..]);
    let first_line = 1 + text[..first?].bytes().filter(|&b|b==b'\n').count();
    let last_line = 1 + text[..last].bytes().filter(|&b|b==b'\n').count();
    Some((output, count, first_line, last_line))
}

// One-based line and Unicode scalar column; return UTF-8 byte offsets.
// A trailing CR in CRLF is excluded from the editable line content.
fn draft_location(text: &str, query: &str) -> Option<usize> {
    if text.len() > LITERAL_SCAN_LIMIT || query.is_empty() || query.len() > 20 {return None;}
    let (line,column)=match query.split_once(':') {
        Some((line,column)) if !column.contains(':') => (line,column),
        Some(_) => return None,
        None => (query,"1"),
    };
    let parse = |s:&str| -> Option<usize> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {return None;}
        s.parse::<usize>().ok().filter(|n| *n>0)
    };
    let (line,column)=(parse(line)?,parse(column)?);
    let mut offset=0usize;
    for (index,part) in text.split('\n').enumerate() {
        if index+1==line {
            let content=if offset + part.len() < text.len() {part.strip_suffix('\r').unwrap_or(part)} else {part};
            let relative=if column==1 {0} else {
                content.char_indices().nth(column-1).map(|(i,_)|i)
                    .or_else(|| (content.chars().count()+1==column).then_some(content.len()))?
            };
            return Some(offset+relative);
        }
        offset=offset.checked_add(part.len()+1)?;
    }
    None
}

// One-based Unicode scalar location of a single selection's start. A caret
// between CR and LF denotes the end of the preceding line.
fn draft_position(text:&str, offset:usize) -> Option<(usize,usize)> {
    if text.len()>LITERAL_SCAN_LIMIT || !text.is_char_boundary(offset) {return None;}
    let before=text.get(..offset)?;
    let start=before.rfind('\n').map_or(0,|i|i+1);
    let mut part=&text[start..offset];
    if text.as_bytes().get(offset)==Some(&b'\n') {part=part.strip_suffix('\r').unwrap_or(part);}
    Some((1+before.bytes().filter(|&b|b==b'\n').count(),1+part.chars().count()))
}

// Select the caret's line without consuming its newline or a CRLF terminator.
fn current_line_range(text:&str, caret:usize) -> Option<std::ops::Range<usize>> {
    if text.len()>LITERAL_SCAN_LIMIT || !text.is_char_boundary(caret) {return None;}
    let start=text.get(..caret)?.rfind('\n').map_or(0,|i|i+1);
    let tail=text.get(start..)?;
    let newline=tail.find('\n');
    let mut end=start+newline.unwrap_or(tail.len());
    if newline.is_some() && text.as_bytes().get(end.wrapping_sub(1))==Some(&b'\r') {end-=1;}
    Some(start..end)
}

fn line_ending_review(preserved:usize, assigned:usize, crlf:bool) -> String {
    format!("Line endings: {preserved} separators preserved from uniquely matched lines; {assigned} new, changed or ambiguous separators use {}. The UTF-8 BOM is preserved. The text diff does not show line-ending bytes.", if crlf {"CRLF"} else {"LF"})
}

// Working paths and branch names are untrusted display strings. Keep the
// reviewed identity visible without allowing control or bidi characters to
// change the surrounding confirmation text.
fn project_text_identity(value: &str) -> String {
    let mut output=String::new();
    for c in value.chars() {
        if c.is_control() || matches!(c, '\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}') {
            output.extend(c.escape_default());
        } else { output.push(c); }
    }
    output
}

// Preview only bounded representative literals; make whitespace and controls
// visible without copying content outside the local review panel.
fn replacement_preview(text: &str) -> String {
    let mut shown=String::new();
    let mut chars=text.chars();
    for c in chars.by_ref().take(120) {
        if c=='\\' {shown.push_str("\\\\");} else if c==' ' {shown.push_str("\\u{20}");}
        else if c.is_whitespace() || c.is_control() || matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}') {
            shown.extend(c.escape_default());
        } else {shown.push(c);}
    }
    if chars.next().is_some() {shown.push_str("… [truncated]");}
    if shown.is_empty() {"(empty)".into()} else {shown}
}

// Search a typed literal against the draft without changing text or authority.
fn find_draft_literal(text:&str, query:&str, selection:std::ops::Range<usize>, next:bool,
    insensitive:bool, whole_word:bool) -> Option<std::ops::Range<usize>> {
    if text.len()>LITERAL_SCAN_LIMIT || query.is_empty() || query.len()>4096
        || text.get(selection.clone()).is_none() {return None;}
    let folded_text=insensitive.then(||text.to_ascii_lowercase());
    let folded_query=insensitive.then(||query.to_ascii_lowercase());
    let haystack=folded_text.as_deref().unwrap_or(text);
    let needle=folded_query.as_deref().unwrap_or(query);
    let mut first=None; let mut last=None; let mut previous=None; let mut following=None;
    for range in literal_ranges(text, haystack, needle, whole_word) {
        if range==selection {continue;}
        if first.is_none() {first=Some(range.clone());}
        if range.end<=selection.start {previous=Some(range.clone());}
        if range.start>=selection.end && following.is_none() {following=Some(range.clone());}
        last=Some(range);
    }
    if next {following.or(first)} else {previous.or(last)}
}

#[cfg(test)]
mod navigation_tests {
    #[test]
    fn find_focus_shortcuts_require_exact_keys_and_focus() {
        use super::project_find_focus as key;
        assert_eq!(key("f",true,false,false,false,true,false),Some(true));
        assert_eq!(key("escape",false,false,false,false,false,true),Some(false));
        assert_eq!(key("f",true,false,false,false,false,true),None);
        assert_eq!(key("f",true,true,false,false,true,false),None);
        assert_eq!(key("f",true,false,true,false,true,false),None);
        assert_eq!(key("escape",false,false,false,false,true,false),None);
    }
    use super::{adjacent_literal, current_line_range, draft_location, draft_position, find_draft_literal, literal_matches, replace_literal_all, replace_typed_literal_all, replacement_preview, LITERAL_SCAN_LIMIT};
    #[::core::prelude::v1::test]
    fn typed_literal_search_wraps_and_respects_unicode_and_word_boundaries() {
        let text="😀 cat cat_ CAT";
        assert_eq!(find_draft_literal(text,"cat",0..0,true,false,true),Some(5..8));
        assert_eq!(find_draft_literal(text,"cat",5..8,true,true,true),Some(14..17));
        assert_eq!(find_draft_literal(text,"cat",5..8,false,true,true),Some(14..17));
        assert_eq!(find_draft_literal(text,"cat",1..1,true,false,false),None);
        assert_eq!(find_draft_literal(text,"",0..0,true,false,false),None);
        assert_eq!(find_draft_literal("only","only",0..4,true,false,false),None);
        assert_eq!(find_draft_literal("é É","é",0..0,true,true,false),Some(0..2));
    }

    #[::core::prelude::v1::test]
    fn typed_replace_all_preserves_utf8_crlf_and_bounds() {
        assert_eq!(replace_typed_literal_all("Éa\r\néA\r\nÉA", "Éa", "x", true, false), Some(("x\r\néA\r\nx".into(), 2, 1, 3)));
        assert_eq!(replace_typed_literal_all("cat cat_ cat!", "cat", "", false, true), Some((" cat_ !".into(), 2, 1, 1)));
        assert_eq!(replace_typed_literal_all("aaaa", "aa", "b", false, false), Some(("bb".into(), 2, 1, 1)));
        assert_eq!(replace_typed_literal_all("xa-a-a ", "a-a", "X", false, true), Some(("xa-X ".into(), 1, 1, 1)));
        assert_eq!(find_draft_literal("xa-a-a ", "a-a", 0..0, true, false, true), Some(3..6));
        assert_eq!(literal_matches("xa-a-a ", 3..6, true, false, true).unwrap().2, 1);
        assert_eq!(replace_typed_literal_all("éa-a-a ", "a-a", "X", false, true), Some(("éa-X ".into(), 1, 1, 1)));
        assert!(replace_typed_literal_all("abc", "", "x", false, false).is_none());
        assert!(replace_typed_literal_all("abc", "z", "x", false, false).is_none());
        assert!(replace_typed_literal_all(&"a".repeat(LITERAL_SCAN_LIMIT), "a", "xx", false, false).is_none());
    }
    #[::core::prelude::v1::test]
    fn line_ending_review_names_preserved_and_assigned_boundaries() {
        let lf=super::line_ending_review(3,2,false);
        assert!(lf.contains("3 separators preserved") && lf.contains("2 new, changed") && lf.contains("use LF"));
        assert!(super::line_ending_review(0,1,true).contains("use CRLF"));
    }
    #[::core::prelude::v1::test]
    fn checkout_identity_does_not_render_control_or_bidi_marks() {
        assert_eq!(super::project_text_identity("src/a b.rs"),"src/a b.rs");
        assert_eq!(super::project_text_identity("main\u{202e}x\n"),"main\\u{202e}x\\n");
    }
    #[::core::prelude::v1::test]
    fn literal_status_cache_tracks_selection_case_and_draft() {
        let mut cache=super::LiteralStatusCache::default();
        let mut key=super::LiteralStatusKey {draft:[1;32],selection:0..3,insensitive:false,whole_word:false};
        assert_eq!(cache.status("cat CAT",key.clone()),"Case-sensitive match 1 of 1");
        assert_eq!(cache.status("cat CAT",key.clone()),"Case-sensitive match 1 of 1");
        key.insensitive=true;
        assert_eq!(cache.status("cat CAT",key.clone()),"ASCII-insensitive match 1 of 2");
        key.selection=4..7;
        assert_eq!(cache.status("cat CAT",key.clone()),"ASCII-insensitive match 2 of 2");
        key.draft=[2;32];key.selection=0..3;key.whole_word=true;
        assert_eq!(cache.status("cat cat_",key),"ASCII-insensitive match 1 of 1");
        let full="é".repeat(LITERAL_SCAN_LIMIT/2);
        assert_eq!(super::literal_matches(&full,0..full.len(),true,true,true),Some((None,Some(1),1)));
        assert_eq!(super::literal_matches("xa-a-a ",3..6,true,false,true),Some((None,Some(1),1)));
    }
    #[::core::prelude::v1::test]
    fn typed_match_count_shares_navigation_boundaries_and_invalidates_cache() {
        let mut cache=super::TypedStatusCache::default();
        let mut key=super::TypedStatusKey {draft:[1;32],query:"a-a".into(),selection:3..6,insensitive:false,whole_word:true};
        assert_eq!(cache.status("xa-a-a ",key.clone()),"Typed match 1 of 1");
        key.query="cat".into();key.selection=0..0;key.insensitive=true;
        assert_eq!(cache.status("cat cat_ CAT",key.clone()),"2 non-overlapping typed matches");
        key.selection=9..12;
        assert_eq!(cache.status("cat cat_ CAT",key.clone()),"Typed match 2 of 2");
        key.draft=[2;32];key.query="é".into();key.selection=0..2;key.whole_word=false;
        assert_eq!(cache.status("é É é",key.clone()),"Typed match 1 of 2");
        key.query.clear();
        assert_eq!(cache.status("é É é",key),"Enter a literal to count typed matches.");
    }
    #[::core::prelude::v1::test]
    fn replacement_preview_is_bounded_and_shows_whitespace() {
        assert_eq!(replacement_preview(""),"(empty)");
        assert_eq!(replacement_preview("a b\n\t"),"a\\u{20}b\\n\\t");
        assert!(replacement_preview("\u{202e}").contains("\\u{202e}"));
        assert_eq!(replacement_preview("\u{a0}"),"\\u{a0}");
        assert!(replacement_preview(&"x".repeat(121)).ends_with("… [truncated]"));
    }

    #[::core::prelude::v1::test]
    fn selection_start_location_uses_unicode_and_crlf() {
        let text="a😀\r\né\r\n";
        assert_eq!(draft_position(text,0),Some((1,1)));
        assert_eq!(draft_position(text,1),Some((1,2)));
        assert_eq!(draft_position(text,5),Some((1,3)));
        assert_eq!(draft_position(text,6),Some((1,3)));
        assert_eq!(draft_position(text,7),Some((2,1)));
        assert_eq!(draft_position(text,9),Some((2,2)));
        assert_eq!(draft_position(text,11),Some((3,1)));
        assert_eq!(draft_position(text,2),None);
        assert_eq!(draft_position(text,12),None);
        for offset in [0,1,5,7,9,11] {
            let (line,column)=draft_position(text,offset).unwrap();
            assert_eq!(draft_location(text,&format!("{line}:{column}")),Some(offset));
        }
    }
    #[::core::prelude::v1::test]
    fn current_line_selection_respects_unicode_crlf_and_empty_lines() {
        let text="a😀\r\n月x\n\n";
        assert_eq!(current_line_range(text,1),Some(0..5));
        assert_eq!(current_line_range(text,7),Some(7..11));
        assert_eq!(current_line_range(text,12),Some(12..12));
        assert_eq!(current_line_range(text,2),None);
        assert_eq!(current_line_range(text,text.len()+1),None);
        assert_eq!(current_line_range("a\r",1),Some(0..2));
    }

    #[::core::prelude::v1::test]
    fn line_column_uses_unicode_boundaries_and_preserves_crlf() {
        let text="a😀\r\n月x\n";
        assert_eq!(draft_location(text,"1:2"),Some(1));
        assert_eq!(draft_location(text,"1:3"),Some(5));
        assert_eq!(draft_location(text,"2:2"),Some(10));
        assert_eq!(draft_location(text,"3"),Some(12));
        for q in ["0", "1:0", "1:4", "4", "2:1:1", "1:", " 1", "99999999999999999999"] {
            assert_eq!(draft_location(text,q),None);
        }
    }

    #[::core::prelude::v1::test]
    fn literal_navigation_wraps_on_utf8_boundaries() {
        let text = "😀 x 😀\r\n😀";
        assert_eq!(adjacent_literal(text, 0..4, true, false, false), Some(7..11));
        assert_eq!(adjacent_literal(text, 0..4, false, false, false), Some(13..17));
        assert_eq!(adjacent_literal(text, 1..4, true, false, false), None);
        assert_eq!(adjacent_literal(text, 0..0, true, false, false), None);
        assert_eq!(adjacent_literal("one", 0..3, true, false, false), None);
        assert_eq!(literal_matches("aaaa", 0..2, true, false, false), Some((Some(2..4), Some(1), 2)));
        assert_eq!(literal_matches("aaaa", 1..3, true, false, false), Some((None, None, 2)));
        assert!(literal_matches(&"a".repeat(LITERAL_SCAN_LIMIT + 1), 0..1, true, false, false).is_none());
        assert_eq!(literal_matches("Éa éA ÉA", 0..3, true, true, false), Some((Some(8..11), Some(1), 2)));
        assert_eq!(literal_matches("a A", 0..1, true, false, false), Some((None, Some(1), 1)));
        assert_eq!(literal_matches("a A", 0..1, true, true, false), Some((Some(2..3), Some(1), 2)));
        assert_eq!(literal_matches("cat cat_ écat cat!", 0..3, true, false, true), Some((Some(15..18), Some(1), 2)));
        assert_eq!(literal_matches("a A", 0..1, true, true, true), Some((Some(2..3), Some(1), 2)));
        assert_eq!(replace_literal_all("Éa éA ÉA", 0..3, "x", true, false), Some(("x éA x".into(), 2, 1, 1)));
        assert_eq!(replace_literal_all("cat cat_ cat!", 0..3, "", false, true), Some((" cat_ !".into(), 2, 1, 1)));
        assert_eq!(replace_literal_all("aaaa", 0..2, "b", false, false), Some(("bb".into(), 2, 1, 1)));
        assert_eq!(replace_literal_all("a\r\nb\na", 0..1, "x", false, false), Some(("x\r\nb\nx".into(), 2, 1, 3)));
        assert!(replace_literal_all("abc", 0..0, "x", false, false).is_none());
        assert!(replace_literal_all(&"a".repeat(LITERAL_SCAN_LIMIT), 0..1, "xx", false, false).is_none());
    }
}

#[derive(Clone,Copy)]
struct EditFrame { serial:u64, editor:u64, generation:u64, draft:[u8;32] }

pub(super) struct Editor {
    id:u64,
    generation:u64,
    find_insensitive: bool,
    find_whole_word: bool,
    literal_status: std::cell::RefCell<LiteralStatusCache>,
    typed_status: std::cell::RefCell<TypedStatusCache>,
    preserve_crlf: bool,
    replacement: Entity<InputState>,
    search: Entity<InputState>,
    search_status: Option<&'static str>,
    location: Entity<InputState>,
    location_status: Option<&'static str>,
    replacement_review: Option<(std::ops::Range<usize>, String)>,
    replacement_all_review: Option<(std::ops::Range<usize>, String, usize, usize, usize)>,
    replacement_all_status: Option<&'static str>,
    typed_all_review: Option<(String, String, usize, usize, usize)>,
    typed_all_status: Option<&'static str>,
    owner: Selection,
    profile: Arc<OrdinaryProfile>,
    input: Entity<TextareaState>,
    keys: InputKeys,
    _watch: Subscription,
    _replacement_watch: Subscription,
    _search_watch: Subscription,
    _location_keys: Subscription,
    _location_ime: Subscription,
    _search_ime: Subscription,
    edit: Option<ProjectTextEdit>,
    review: Option<ProjectTextSaveReview>,
    diff_page: usize,
    blocked: bool,
    recovery_discard: bool,
    draft_discard: Option<[u8;32]>,
}
impl Editor {
    fn advance(&mut self) { self.replacement_review=None; self.replacement_all_review=None; self.typed_all_review=None; self.draft_discard=None; self.generation=self.generation.wrapping_add(1); }
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        view.section == Section::Code && !view.closing
            && view.selected.as_ref() == Some(&self.owner)
            && view.saved.sidebar.active.as_ref() == Some(&self.owner)
            && Arc::ptr_eq(&self.profile, &view.saved.profile)
    }

    fn new(owner: Selection, profile: Arc<OrdinaryProfile>, edit: ProjectTextEdit,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(w, cx).auto_grow(8, 24);
            input.set_value(edit.text().to_owned(), w, cx);
            input
        });
        let replacement = cx.new(|cx| InputState::new(w,cx).placeholder("Replacement text (empty deletes)").validate(|s,_|s.len() <= 4096));
        let search = cx.new(|cx| InputState::new(w,cx).placeholder("Find literal text").validate(|s,_|s.len() <= 4096));
        let location = cx.new(|cx| InputState::new(w,cx).placeholder("Line:column").validate(|s,_|s.len() <= 20));
        // Re-render the reviewed preview when replacement text changes.
        let replacement_watch=cx.observe_in(&replacement,w,|_,_,_,cx|cx.notify());
        let search_watch=cx.observe_in(&search,w,|_,_,_,cx|cx.notify());
        let watch = cx.subscribe_in(&input, w, |this, field, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(editor)=this.document_viewer.as_mut().and_then(|v|v.text_edit.as_mut())
                    .filter(|e|e.input.entity_id()==field.entity_id()) {
                    editor.recovery_discard=false;
                    editor.advance();
                }
                cx.notify();
            }
        });
        let location_marked=std::rc::Rc::new(std::cell::Cell::new(false));
        let location_commit=std::rc::Rc::new(std::cell::Cell::new(0u64));
        let observed=location_marked.clone();
        let commit=location_commit.clone();
        let location_ime=cx.observe_in(&location,w,move |_,field,w,cx| {
            let marked=field.update(cx,|i,cx|i.marked_text_range(w,cx).is_some());
            if observed.replace(marked) && !marked {
                let generation=commit.get().wrapping_add(1).max(1);
                commit.set(generation);
                let pending=commit.clone();
                w.on_next_frame(move |_,_| {
                    if pending.get()==generation {pending.set(0);}
                });
            }
        });
        let search_marked=std::rc::Rc::new(std::cell::Cell::new(false));
        let search_commit=std::rc::Rc::new(std::cell::Cell::new(0u64));
        let observed_search=search_marked.clone();
        let pending_search=search_commit.clone();
        let search_ime=cx.observe_in(&search,w,move |_,field,w,cx| {
            let marked=field.update(cx,|i,cx|i.marked_text_range(w,cx).is_some());
            if observed_search.replace(marked) && !marked {
                let generation=pending_search.get().wrapping_add(1).max(1);
                pending_search.set(generation);
                let pending=pending_search.clone();
                w.on_next_frame(move |_,_| {
                    if pending.get()==generation {pending.set(0);}
                });
            }
        });
        let draft_focus=input.read(cx).focus_handle(cx);
        let location_focus=location.read(cx).focus_handle(cx);
        let search_focus=search.read(cx).focus_handle(cx);
        let window_id=w.window_handle().window_id();
        let target=cx.weak_entity();
        let draft_weak=input.downgrade();
        let location_weak=location.downgrade();
        let search_weak=search.downgrade();
        let location_keys=cx.intercept_keystrokes(move |event,w,cx| {
            let key=&event.keystroke;
            if w.window_handle().window_id()!=window_id || !w.is_visible() || !w.is_window_active()
                || event.input_preference!=InputPreference::KeyBindings
                || super::super::shortcuts::native_composition() {return;}
            let open=key.key=="g" && key.modifiers.control && !key.modifiers.shift
                && !key.modifiers.alt && !key.modifiers.platform && draft_focus.is_focused(w);
            let cancel=key.key=="escape" && !key.modifiers.control && !key.modifiers.shift
                && !key.modifiers.alt && !key.modifiers.platform && location_focus.is_focused(w);
            let submit=key.key=="enter" && !key.modifiers.control && !key.modifiers.shift
                && !key.modifiers.alt && !key.modifiers.platform && location_focus.is_focused(w);
            let find=project_find_focus(&key.key,key.modifiers.control,key.modifiers.shift,
                key.modifiers.alt,key.modifiers.platform,draft_focus.is_focused(w),search_focus.is_focused(w));
            if !open && !cancel && !submit && find.is_none() {return;}
            if (submit && location_commit.get()!=0) || (find == Some(false) && search_commit.get()!=0) {
                w.prevent_default();cx.stop_propagation();return;
            }
            let (Some(draft),Some(location),Some(search))=(draft_weak.upgrade(),location_weak.upgrade(),search_weak.upgrade()) else{return;};
            if draft.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())
                || location.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())
                || search.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
            let handled=target.update(cx,|this,cx| {
                let Some(editor)=this.document_viewer.as_ref().filter(|v|!v.pending&&!v.saving)
                    .and_then(|v|v.text_edit.as_ref())
                    .filter(|e|e.input.entity_id()==draft.entity_id() && e.location.entity_id()==location.entity_id()
                        && e.search.entity_id()==search.entity_id()) else {return false;};
                if !editor.current(this) || editor.blocked || editor.review.is_some() || editor.keys.pending()
                    || editor.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some()) {return false;}
                if submit {
                    let Some(view)=this.document_viewer.as_ref() else{return false;};
                    let frame=EditFrame {serial:view.serial,editor:editor.id,generation:editor.generation,
                        draft:Sha256::digest(draft.read(cx).value().as_bytes()).into()};
                    this.project_text_goto(frame,w,cx);
                } else if find == Some(true) {search.read(cx).focus_handle(cx).focus(w,cx);}
                else if find == Some(false) {draft.read(cx).focus_handle(cx).focus(w,cx);}
                else if open {location.read(cx).focus_handle(cx).focus(w,cx);}
                else {draft.read(cx).focus_handle(cx).focus(w,cx);}
                true
            }).unwrap_or(false);
            if handled {w.prevent_default();cx.stop_propagation();}
        });
        let keys = InputKeys::new(&input, w, cx, |_, _, _, _, _| false);
        Self { id:NEXT_DOCUMENT_VIEW.fetch_add(1,Ordering::Relaxed), generation:0, find_insensitive:false, find_whole_word:false, literal_status:Default::default(), typed_status:Default::default(), preserve_crlf:false, replacement, search, search_status:None, location, location_status:None, replacement_review:None, replacement_all_review:None, replacement_all_status:None, typed_all_review:None, typed_all_status:None, owner, profile, input, keys, _watch:watch, _replacement_watch:replacement_watch, _search_watch:search_watch, _location_keys:location_keys, _location_ime:location_ime, _search_ime:search_ime, edit:Some(edit), review:None, diff_page:0, blocked:false, recovery_discard:false, draft_discard:None }
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn project_text_editor_private(&self) -> bool {
        self.document_viewer.as_ref().is_some_and(|v| v.text_edit.is_some())
    }

    pub(in crate::ordinary_startup_view) fn project_text_edit_blocks_close(&mut self, cx:&mut Context<Self>) -> bool {
        if let Some(v) = self.document_viewer.as_mut().filter(|v| v.text_edit.is_some()) {
            v.notice = if v.saving { "Wait for the reviewed file save to finish." }
                else { "Finish or explicitly discard the text editor before leaving." }.into();
            cx.notify();
            return true;
        }
        false
    }

    fn project_text_frame(&self, frame:EditFrame,cx:&App)->Option<&Editor> {
        self.document_viewer.as_ref().filter(|v|v.serial==frame.serial&&!v.pending&&!v.saving)
            .and_then(|v|v.text_edit.as_ref())
            .filter(|e|e.id==frame.editor&&e.generation==frame.generation
                && <[u8;32]>::from(Sha256::digest(e.input.read(cx).value().as_bytes()))==frame.draft)
    }

    fn project_text_frame_mut(&mut self, frame:EditFrame,cx:&App)->Option<&mut Editor> {
        self.project_text_frame(frame,cx)?;
        self.document_viewer.as_mut().filter(|v|v.serial==frame.serial&&!v.saving&&!v.pending)
            .and_then(|v|v.text_edit.as_mut())
            .filter(|e|e.id==frame.editor&&e.generation==frame.generation)
    }

    fn project_text_goto(&mut self,frame:EditFrame,w:&mut Window,cx:&mut Context<Self>) {
                            if self.project_text_frame(frame,cx).is_none_or(|e| !e.current(self)) {return;}
                            let Some(e)=self.project_text_frame_mut(frame,cx) else{return;};
                            if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                                || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                                || e.keys.composing(&e.input,w,cx)
                                || e.location.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                            let input=e.input.clone();
                            let field=input.read(cx);
                            if field.has_multiple_selections() { e.location_status=Some("Close extra selections before navigating."); cx.notify(); return; }
                            let query=e.location.read(cx).value();
                            let target=draft_location(field.value().as_ref(),query.as_ref());
                            match target {
                                Some(offset) => {
                                    e.location_status=None;
                                    input.update(cx,|i,cx|{i.set_selected_range(offset..offset,cx);i.focus(w,cx);});
                                }
                                None => e.location_status=Some("Enter an existing line and column. The draft must fit 1 MiB."),
                            }
                            cx.notify();
    }

    fn project_text_owner_idle(&self) -> bool {
        !self.document_draft_busy() && !self.background_writes_active()
            && self.section == Section::Code && !self.closing
            && self.selected.is_some() && self.selected == self.saved.sidebar.active
    }

    pub(super) fn project_text_edit_button(&self, v:&Viewer, doc:&Snapshot, cx:&mut Context<Self>) -> impl IntoElement {
        let expected=(v.serial,doc.stamp,v.text_target);
        let eligible=v.text_target.is_some_and(|(generation,index)|
            v.project.as_ref().is_some_and(|b|b.may_edit_text(generation,index)));
        let label=if !eligible || !matches!(&doc.content,Content::Text(_)) {"Read-only preview"}
            else if doc.bytes>65536 {"Read-only (over 64 KiB)"} else {"Edit project text"};
        Button::new("ordinary.document.project.edit")
            .label(label)
            .on_activate(!eligible || !matches!(&doc.content, Content::Text(_)) || doc.bytes > 65536
                || v.pending || v.saving || v.comments.active || v.comments.writing
                || v.comments.capturing || v.comments.speech_busy() || !self.project_text_owner_idle(),
                cx.listener(move|this,_,w,cx|this.begin_project_text_edit(expected,w,cx)))
    }

    fn begin_project_text_edit(&mut self, expected:(u64,u64,Option<(u64,usize)>), w:&mut Window, cx:&mut Context<Self>) {
        if !self.project_text_owner_idle() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(selection) = self.selected.clone() else {return;};
        let profile = self.saved.profile.clone();
        let Some(v) = self.document_viewer.as_mut().filter(|v| !v.pending && !v.saving && v.text_edit.is_none()
            && !v.comments.active && !v.comments.writing && !v.comments.capturing && !v.comments.speech_busy()) else {return;};
        if (v.serial,v.snapshot.as_ref().map_or(0,|d|d.stamp),v.text_target)!=expected {return;}
        let Some((generation,index)) = v.text_target else {return;};
        if !v.project.as_ref().is_some_and(|b|b.may_edit_text(generation,index)){return;}
        let Some(doc) = v.snapshot.as_ref().filter(|doc| matches!(&doc.content,Content::Text(_)) && doc.bytes <= 65536) else {return;};
        let Some(owner) = v.project.as_ref().filter(|b| !b.from_message).and_then(|b| b.owner.clone()) else {return;};
        let serial = v.serial;
        let stamp = doc.stamp;
        let sha = doc.sha.clone();
        let budget = Deadline::new(v.live.clone());
        v.pending = true;
        v.notice = "Verifying the exact project text file…".into();
        let job = cx.background_executor().spawn(async move {
            budget.check()?;
            let guard = owner.lock().map_err(|_| project::STALE)?;
            guard.begin_text_edit(generation,index,&sha,budget.until)
                .map_err(|_| "This file is unavailable for managed text editing. Refresh the preview if it changed.")
        });
        self.app_control.suspend_document_frame();
        cx.spawn_in(w, async move |this,cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this,w,cx| {
                let current = this.section == Section::Code && !this.closing
                    && this.selected.as_ref()==Some(&selection) && this.saved.sidebar.active.as_ref()==Some(&selection)
                    && Arc::ptr_eq(&profile,&this.saved.profile);
                let Some(v)=this.document_viewer.as_mut().filter(|v| v.serial==serial
                    && v.snapshot.as_ref().is_some_and(|d|d.stamp==stamp)) else {return;};
                v.pending=false;
                match result {
                    Ok(edit) if current => {
                        let editor=Editor::new(selection,profile,edit,w,cx);
                        editor.input.read(cx).focus_handle(cx).focus(w,cx);
                        v.text_edit=Some(editor);
                        v.notice.clear();
                    }
                    Ok(_) => v.notice=project::STALE.into(),
                    Err(reason) => v.notice=reason.into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_project_text(&mut self,frame:EditFrame, undo:bool, w:&mut Window,cx:&mut Context<Self>) {
        if self.project_text_frame(frame,cx).is_none(){return;}
        if !self.project_text_owner_idle() || !w.is_visible() || !w.is_window_active()
            || self.document_viewer.as_ref().and_then(|v|v.text_edit.as_ref()).is_none_or(|e|!e.current(self)) {return;}
        let Some(v)=self.document_viewer.as_mut().filter(|v|!v.pending && !v.saving) else{return;};
        let Some(editor)=v.text_edit.as_mut().filter(|e|!e.blocked && e.review.is_none()) else{return;};
        if editor.keys.composing(&editor.input,w,cx) {return;}
        let Some(edit)=editor.edit.as_ref() else{return;};
        let mut proposed=editor.input.read(cx).value().to_string();
        if undo {
            if proposed!=edit.text() {return;}
            let Some(old)=edit.undo_text() else{return;};
            proposed=old.to_owned();
            // Previewing saved undo is itself an undoable draft edit. set_value
            // would clear the editor's local undo history even if review fails.
            if editor.input.read(cx).value().as_ref()!=proposed.as_str() {
                editor.input.update(cx,|i,cx|i.replace_all(proposed.clone(),w,cx));
            }
        }
        if (!undo && proposed==edit.text()) || edit.recovery_text().is_some() {return;}
        let reviewed=if undo {edit.review_undo()} else if edit.normalizes_line_endings() {
            edit.review_preserving_line_endings(&proposed,editor.preserve_crlf)
        } else {edit.review(&proposed)};
        match reviewed {
            Ok(review) if review.text()==editor.input.read(cx).value().as_ref() => {
                editor.diff_page=0;
                editor.review=Some(review);
                editor.advance();
                v.notice="Review the exact change and confirm only when ready.".into();
            }
            _=>v.notice="The proposed text cannot be saved within the managed text limits. Your draft remains in the editor.".into(),
        }
        cx.notify();
    }

    fn confirm_project_text(&mut self,frame:EditFrame,w:&mut Window,cx:&mut Context<Self>) {
        if self.project_text_frame(frame,cx).is_none(){return;}
        if !self.project_text_owner_idle() || !w.is_visible() || !w.is_window_active()
            || self.document_viewer.as_ref().and_then(|v|v.text_edit.as_ref()).is_none_or(|e|!e.current(self)) {return;}
        let Some(v)=self.document_viewer.as_mut().filter(|v|!v.pending && !v.saving) else{return;};
        let Some(owner)=v.project.as_ref().and_then(|b|b.owner.clone()) else{return;};
        let Some(editor)=v.text_edit.as_mut().filter(|e|!e.blocked) else{return;};
        if editor.keys.composing(&editor.input,w,cx) {return;}
        if editor.review.as_ref().is_none_or(|r|r.text()!=editor.input.read(cx).value().as_ref()) {return;}
        let Some(review)=editor.review.take() else{return;};
        let Some(mut edit)=editor.edit.take() else{return;};
        editor.advance();
        let editor_id=editor.id;
        let submitted=editor.input.read(cx).value().to_string();
        // The old preview can retain a deny-write handle. Release it only
        // after the exact full draft has been reviewed and confirmed.
        v.snapshot=None;
        v.selection=Default::default();
        v.reading=Default::default();
        v.comments.reset();
        v.raster=None;
        let serial=v.serial;
        let budget=Deadline::new(v.live.clone()).with_profile(self.saved.profile.clone());
        v.saving=true;
        v.notice="Saving the reviewed project text…".into();
        let job=cx.background_executor().spawn(async move {
            let result=(||{
                budget.check().map_err(|_|musebench_platform::ordinary_profile::ColdComposerError::Stale)?;
                let mut guard=owner.lock().map_err(|_|musebench_platform::ordinary_profile::ColdComposerError::Stale)?;
                guard.save_text_edit(&mut edit,review,budget.until)?;
                let next=guard.open_text_edit_preview(&edit,budget.until).ok()
                    .and_then(|file| Snapshot::from_held(file,&budget).ok()).map(Arc::new);
                Ok::<_,musebench_platform::ordinary_profile::ColdComposerError>((next,guard.page()))
            })();
            (edit,result)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (edit,result)=job.await;
            let _=this.update_in(cx,|this,_w,cx|{
                let current=this.document_viewer.as_ref().and_then(|v|v.text_edit.as_ref()).is_some_and(|e|e.current(this));
                let Some(v)=this.document_viewer.as_mut().filter(|v|v.serial==serial) else{return;};
                let Some(editor)=v.text_edit.as_mut().filter(|e|e.id==editor_id) else{return;};
                v.saving=false;
                editor.advance();
                match result {
                    Ok((next,page)) if current=>{
                        let generation=page.generation;
                        if let Some(browser)=v.project.as_mut(){browser.set_edit_page(page);}
                        v.text_target=v.text_target.filter(|_|next.is_some()).map(|(_,index)|(generation,index));
                        v.snapshot=next;
                        if editor.input.read(cx).value().as_ref()==submitted.as_str()
                            && edit.text()==submitted.as_str() {
                            // The input already contains the saved text. Resetting
                            // it here would silently discard its local undo history.
                            v.notice="Saved the reviewed bytes. Editor undo remains available; saved undo can also be reviewed.".into();
                        }else{
                            v.notice="Saved the reviewed bytes. Editor text remains for a separate review.".into();
                        }
                    }
                    Ok(_)=>{
                        editor.blocked=true;
                        v.notice="The save finished, but the selected project changed. Close and reopen the project file.".into();
                    }
                    Err(_)=>{
                        editor.blocked=true;
                        v.text_target=None;
                        v.notice="The file save could not be confirmed. The edited text is retained. Copy it if needed, then reopen the project file to verify its current bytes.".into();
                    }
                }
                editor.edit=Some(edit);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn discard_project_text_recovery(&mut self,frame:EditFrame,w:&mut Window,cx:&mut Context<Self>) {
        if self.project_text_frame(frame,cx).is_none(){return;}
        if !self.project_text_owner_idle() || !w.is_visible() || !w.is_window_active()
            || self.document_viewer.as_ref().and_then(|v|v.text_edit.as_ref()).is_none_or(|e|!e.current(self)){return;}
        let Some(v)=self.document_viewer.as_mut().filter(|v|!v.pending&&!v.saving) else{return;};
        let Some(owner)=v.project.as_ref().and_then(|b|b.owner.clone()) else{return;};
        let Some(editor)=v.text_edit.as_mut().filter(|e|!e.blocked&&e.review.is_none()) else{return;};
        if editor.keys.composing(&editor.input,w,cx) {return;}
        let Some(edit)=editor.edit.as_ref() else{return;};
        if edit.recovery_text().is_none() && (edit.undo_text().is_none() || editor.input.read(cx).value().as_ref()!=edit.text()) {return;}
        if !editor.recovery_discard {
            editor.recovery_discard=true;
            editor.advance();
            v.notice="Review the retained text below. Confirming permanently removes this saved recovery or undo record; the current file stays as it is.".into();
            cx.notify();return;
        }
        let Some(mut edit)=editor.edit.take() else{return;};
        editor.recovery_discard=false;
        editor.advance();
        let editor_id=editor.id;
        let budget=Deadline::new(v.live.clone());
        let serial=v.serial;
        v.saving=true;
        let job=cx.background_executor().spawn(async move{
            let result=owner.lock().map_err(|_|musebench_platform::ordinary_profile::ColdComposerError::Stale)
                .and_then(|guard|guard.discard_text_recovery(&mut edit,budget.until));
            (edit,result)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (edit,result)=job.await;
            let _=this.update_in(cx,|this,_,cx|{
                let current=this.document_viewer.as_ref().and_then(|v|v.text_edit.as_ref()).is_some_and(|e|e.current(this));
                let Some(v)=this.document_viewer.as_mut().filter(|v|v.serial==serial) else{return;};
                let Some(editor)=v.text_edit.as_mut().filter(|e|e.id==editor_id) else{return;};
                editor.advance();
                let unreadable=edit.is_blocked();
                editor.edit=Some(edit);
                v.saving=false;
                if result.is_ok()&&current&&unreadable {
                    editor.blocked=true;
                    v.text_target=None;
                    v.notice="Record forgotten. The current file still cannot be edited as UTF-8 text. Close the editor and reopen the file.".into();
                }
                else if result.is_ok()&&current {v.notice="Recovery record discarded after review.".into();}
                else{editor.blocked=true;v.notice="Recovery record could not be confirmed. Close and reopen the file; retain a copy of the editor text if needed.".into();}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn finish_project_text(&mut self,frame:EditFrame,discard:bool,w:&mut Window,cx:&mut Context<Self>) {
        if self.project_text_frame(frame,cx).is_none(){return;}
        let Some(v)=self.document_viewer.as_mut().filter(|v|!v.pending&&!v.saving) else{return;};
        let Some(editor)=v.text_edit.as_mut() else{return;};
        if editor.keys.pending() || editor.keys.composing(&editor.input,w,cx) || !w.is_window_active() || !w.is_visible() {return;}
        let Some(edit)=editor.edit.as_ref() else{return;};
        let dirty=editor.input.read(cx).value().as_ref()!=edit.text();
        if editor.review.is_some() || (!discard && (editor.blocked || dirty)) {return;}
        if discard && (dirty || editor.blocked) && editor.draft_discard!=Some(frame.draft) {
            editor.recovery_discard=false;
            editor.advance();
            editor.draft_discard=Some(frame.draft);
            v.notice="Closing will lose this editor draft. Copy it first if needed. Saved files and protected records will stay unchanged.".into();
            cx.notify();
            return;
        }
        v.text_edit=None;
        v.focus.focus(w,cx);
        v.notice.clear();
        if v.snapshot.is_none() {v.text_target=None;}
        else { self.show_document_page(0,2,cx); }
        cx.notify();
    }

    pub(super) fn render_project_text_editor(&self,v:&Viewer,e:&Editor,cx:&mut Context<Self>)->AnyElement {
        let value=e.input.read(cx).value();
        let frame=EditFrame{serial:v.serial,editor:e.id,generation:e.generation,draft:Sha256::digest(value.as_bytes()).into()};
        let pending=v.saving||v.pending||e.keys.pending();
        let blocked=e.blocked||!e.current(self);
        let mut panel=div().id("ordinary.document.project.text-editor").size_full().overflow_y_scroll().flex().flex_col().gap_2().p_3()
            .bg(cx.theme().background).text_color(cx.theme().foreground).track_focus(&v.focus)
            .role(Role::Group).aria_label("Managed project text edit");
        panel=panel.child("Edit managed project text")
            .child("Changes stay in this editor until explicitly reviewed and saved. UTF-8 text only, up to 64 KiB. Uniform line endings and BOM are preserved.")
            .child(div().id("ordinary.document.project.edit.status").role(Role::Status).child(v.notice.clone()));
        if let Some(edit)=&e.edit {
            let changed=value.as_ref()!=edit.text();
            let recovery=edit.recovery_text().is_some();
            if edit.normalizes_line_endings() {
                panel=panel.child("This file has mixed line endings or lone CR characters. The draft displays line breaks uniformly. Uniquely matched lines retain their original separators; new, changed or repeated lines use the selected style. Original bytes are retained for reviewed undo.")
                    .child(Button::new("ordinary.document.project.edit.line-ending")
                        .label(if e.preserve_crlf {"New or ambiguous line breaks: CRLF"} else {"New or ambiguous line breaks: LF"})
                        .on_activate(pending||blocked||recovery||e.review.is_some(),cx.listener(move |this,_,w,cx| {
                            if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                            let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                            if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                                || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some() || !edit.normalizes_line_endings())
                                || e.keys.composing(&e.input,w,cx) {return;}
                            e.preserve_crlf=!e.preserve_crlf; e.advance(); cx.notify();
                        })));
            }
            let checkout=edit.checkout_branch();
            panel=if let Some(branch)=checkout {
                panel.child(format!("Checkout working file · {}",project_text_identity(edit.path())))
                    .child(format!("Branch · {}",project_text_identity(branch)))
                    .child("Review your changes before saving. Saving keeps a protected backup and leaves the Git index unchanged. It creates no commit.")
            } else {
                panel.child(format!("Private project file · {}",project_text_identity(edit.path())))
            };
            panel=panel.child(format!("{} UTF-8 draft bytes",value.len()));
            if value.len()>65536 {
                panel=panel.child("Draft exceeds 64 KiB. Shorten it before review or copy the draft elsewhere.");
            }
            if let Some(recovery_text)=edit.recovery_text() {
                panel=panel.child("An earlier write has a retained recovery record. Copy its text before deciding whether to discard that record.")
                    .child(div().id("ordinary.document.project.edit.recovery").font_family("Consolas")
                        .max_h(px(150.)).overflow_y_scroll().child(recovery_text.to_owned()))
                    .child(Button::new("ordinary.document.project.edit.recovery.copy").label("Copy recovery text")
                        .on_activate(pending,cx.listener(move|this,_,_,cx|{
                            let text=this.project_text_frame(frame,cx)
                                .and_then(|e|e.edit.as_ref()).and_then(ProjectTextEdit::recovery_text);
                            if let Some(text)=text {cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));}
                        })))
                    .child(Button::new("ordinary.document.project.edit.recovery.discard")
                        .label(if e.recovery_discard {"Confirm discard of recovery record"}else{"Review discard recovery record"})
                        .on_activate(pending||blocked,cx.listener(move|this,_,w,cx|this.discard_project_text_recovery(frame,w,cx))));
                if e.recovery_discard {
                    panel=panel.child(Button::new("ordinary.document.project.edit.recovery.cancel")
                        .label("Keep recovery record")
                        .on_activate(pending,cx.listener(move|this,_,_,cx|{
                            if let Some(e)=this.project_text_frame_mut(frame,cx){e.recovery_discard=false;e.advance();cx.notify();}
                        })));
                }
            }
            if !recovery && edit.undo_text().is_some() && e.review.is_none() {
                if e.recovery_discard {
                    panel=panel.child("Saved undo text to be forgotten:")
                        .child(div().id("ordinary.document.project.edit.undo.retained").font_family("Consolas").max_h(px(150.)).overflow_y_scroll().child(edit.undo_text().unwrap_or_default().to_owned()))
                        .child(Button::new("ordinary.document.project.edit.undo.keep").label("Keep saved undo")
                            .on_activate(pending,cx.listener(move|this,_,_,cx|{
                                if let Some(e)=this.project_text_frame_mut(frame,cx){e.recovery_discard=false;e.advance();cx.notify();}
                            })));
                }
                panel=panel.child(Button::new("ordinary.document.project.edit.undo.forget")
                    .label(if e.recovery_discard {"Confirm forget saved undo"} else {"Review forgetting saved undo"})
                    .on_activate(pending||blocked||changed,cx.listener(move|this,_,w,cx|this.discard_project_text_recovery(frame,w,cx))));
            }
            if let Some(review)=&e.review {
                let (body,pages,counts)=OrdinarySavedReports::diff_page(edit.text(),review.text(),e.diff_page,false);
                let page=e.diff_page;
                if review.restores_original_bytes() {
                    panel=panel.child("Reviewed undo restores the exact protected original bytes, including their line endings and BOM.");
                } else if let Some((preserved,assigned,crlf))=review.line_endings() {
                    panel=panel.child(line_ending_review(preserved,assigned,crlf));
                }
                if let Some(branch)=checkout {
                    panel=panel.child(format!("Review working file {} on branch {}",project_text_identity(edit.path()),project_text_identity(branch)))
                        .child("Confirming saves the reviewed working file, retains its protected backup, and leaves the Git index unchanged.");
                }
                panel=panel.child(format!("Proposed file: {} bytes · SHA-256 {}",review.bytes(),review.digest()))
                    .children(counts.map(|(added,removed,approximate,_)|format!("{}+{} / -{} lines",if approximate{"Estimated "}else{""},added,removed)))
                    .child(super::super::reports::comparison_text_with_whitespace(
                        "ordinary.document.project.edit.diff",edit.path(),&body,true,true,cx))
                    .child(div().flex().gap_2()
                        .child(Button::new("ordinary.document.project.edit.diff.previous").label("Previous diff page")
                            .on_activate(pending||page==0,cx.listener(move|this,_,_,cx|{
                                if let Some(e)=this.project_text_frame_mut(frame,cx).filter(|e|e.review.is_some()&&e.diff_page==page){e.diff_page=page-1;e.advance();cx.notify();}
                            })))
                        .child(format!("Diff page {} of {}",page+1,pages.max(1)))
                        .child(Button::new("ordinary.document.project.edit.diff.next").label("Next diff page")
                            .on_activate(pending||page+1>=pages,cx.listener(move|this,_,_,cx|{
                                if let Some(e)=this.project_text_frame_mut(frame,cx).filter(|e|e.review.is_some()&&e.diff_page==page&&page+1<pages){e.diff_page=page+1;e.advance();cx.notify();}
                            }))))
                    .child(div().flex().gap_2()
                        .child(Button::new("ordinary.document.project.edit.confirm").label(if checkout.is_some() {"Confirm save to checkout working file"} else {"Confirm save to project"})
                            .on_activate(pending||blocked,cx.listener(move|this,_,w,cx|this.confirm_project_text(frame,w,cx))))
                        .child(Button::new("ordinary.document.project.edit.back").label("Back to editing")
                            .on_activate(pending,cx.listener(move|this,_,_,cx|{
                                if let Some(e)=this.project_text_frame_mut(frame,cx){e.review=None;e.advance();cx.notify();}
                            }))));
            } else {
                if e.draft_discard==Some(frame.draft) {
                    panel=panel.child(Button::new("ordinary.document.project.edit.keep").label("Keep editing")
                        .on_activate(pending,cx.listener(move|this,_,_,cx|{
                            if let Some(e)=this.project_text_frame_mut(frame,cx).filter(|e|e.draft_discard==Some(frame.draft)) {
                                e.advance();
                                if let Some(v)=this.document_viewer.as_mut(){v.notice.clear();}
                                cx.notify();
                            }
                        })));
                }
                let field=e.input.read(cx);
                let match_status=if field.has_multiple_selections() { "Select one occurrence to navigate".to_owned() }
                    else {e.literal_status.borrow_mut().status(value.as_ref(),LiteralStatusKey {
                        draft:frame.draft, selection:field.selected_range(),
                        insensitive:e.find_insensitive, whole_word:e.find_whole_word,
                    })};
                panel=panel.child("Go to a one-based line and Unicode character column (for example, 12:3). A line alone goes to its start. Press Ctrl+G in the draft to focus this field; Enter navigates and Escape returns to the draft.")
                    .child(Input::new(&e.location).aria_label("Go to line and column").disabled(pending||blocked||recovery))
                    .child(Button::new("ordinary.document.project.edit.goto").label("Go to line and column")
                        .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                            this.project_text_goto(frame,w,cx);
                        })));
                panel=panel.child(Button::new("ordinary.document.project.edit.goto.capture").label("Use selection start as go-to location")
                    .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx)
                            || e.location.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        let field=e.input.read(cx);
                        if field.has_multiple_selections() {e.location_status=Some("Close extra selections before capturing a location.");cx.notify();return;}
                        let location=draft_position(field.value().as_ref(),field.selected_range().start);
                        if let Some((line,column))=location {
                            e.location.update(cx,|i,cx|i.set_value(format!("{line}:{column}"),w,cx));
                            e.location_status=Some("Captured the selection start. Go to line and column returns there while the draft is unchanged.");
                        } else {e.location_status=Some("The selection location is unavailable; the draft must fit 1 MiB.");}
                        cx.notify();
                    })));
                if let Some(status)=e.location_status {panel=panel.child(div().id("ordinary.document.project.edit.goto.status").role(Role::Status).child(status));}
                panel=panel.child(Button::new("ordinary.document.project.edit.select-line").label("Select current line")
                    .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx) {return;}
                        let input=e.input.clone();
                        let field=input.read(cx);
                        if field.has_multiple_selections() || !field.selected_range().is_empty() {
                            e.location_status=Some("Place a single caret in the line first."); cx.notify(); return;
                        }
                        let range=current_line_range(field.value().as_ref(),field.selected_range().start);
                        match range {
                            Some(range) if !range.is_empty() => {
                                e.location_status=None;
                                input.update(cx,|i,cx|{i.set_selected_range(range,cx);i.focus(w,cx);});
                            }
                            Some(_) => e.location_status=Some("The current line is empty."),
                            None => e.location_status=Some("The current line is unavailable; the draft must fit 1 MiB."),
                        }
                        cx.notify();
                    })));
                panel=panel.child("Find literal text in this draft using the selected case and whole-word settings. Press Ctrl+F in the draft to focus Find; Escape returns to the draft.")
                    .child(Input::new(&e.search).aria_label("Find literal text in draft").disabled(pending||blocked||recovery));
                let typed_count=if field.has_multiple_selections() {"Close extra selections to identify the current typed match.".to_owned()}
                    else {e.typed_status.borrow_mut().status(value.as_ref(),TypedStatusKey {
                        draft:frame.draft,query:e.search.read(cx).value().to_string(),selection:field.selected_range(),
                        insensitive:e.find_insensitive,whole_word:e.find_whole_word,
                    })};
                panel=panel.child(div().id("ordinary.document.project.edit.search.count").role(Role::Status).child(typed_count));
                if let Some(status)=e.search_status {panel=panel.child(div().id("ordinary.document.project.edit.search.status").role(Role::Status).child(status));}
                for (next,id,label) in [(false,"ordinary.document.project.edit.search.previous","Previous typed match"),
                    (true,"ordinary.document.project.edit.search.next","Next typed match")] {
                    panel=panel.child(Button::new(id).label(label).on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx)
                            || e.search.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        let input=e.input.clone(); let field=input.read(cx);
                        if field.has_multiple_selections() {e.search_status=Some("Close extra selections before searching.");cx.notify();return;}
                        let query=e.search.read(cx).value();
                        let hit=find_draft_literal(field.value().as_ref(),query.as_ref(),field.selected_range(),next,e.find_insensitive,e.find_whole_word);
                        if let Some(range)=hit {
                            e.search_status=None;
                            input.update(cx,|i,cx|{i.set_selected_range(range,cx);i.focus(w,cx);});
                        } else {e.search_status=Some("No other match. Enter search text and check the 1 MiB draft limit.");}
                        cx.notify();
                    })));
                }
                panel=panel.child(Button::new("ordinary.document.project.edit.find.case")
                    .label(if e.find_insensitive {"Match case: ASCII insensitive"} else {"Match case: sensitive"})
                    .on_activate(pending || blocked || recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e| !e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx) {return;}
                        e.find_insensitive=!e.find_insensitive; e.advance(); cx.notify();
                    })));
                panel=panel.child(Button::new("ordinary.document.project.edit.find.word")
                    .label(if e.find_whole_word {"Whole word: on"} else {"Whole word: off"})
                    .on_activate(pending || blocked || recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e| !e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx) {return;}
                        e.find_whole_word=!e.find_whole_word; e.advance(); cx.notify();
                    })));
                panel=panel.child("Whole word requires adjacent characters to be neither Unicode letters or numbers nor underscore.");
                panel=panel.child(div().id("ordinary.document.project.edit.find.status").role(Role::Status).child(match_status));
                panel=panel.child(div().flex().flex_wrap().gap_2()
                    .children([(false, "previous", "Previous selected text"), (true, "next", "Next selected text")].into_iter().map(|(next, id, label)| {
                        Button::new(format!("ordinary.document.project.edit.find.{id}")).label(label)
                            .on_activate(pending || blocked || recovery, cx.listener(move |this,_,w,cx| {
                                let Some(e)=this.project_text_frame(frame,cx) else{return;};
                                if !e.current(this) || e.blocked || e.review.is_some() || e.keys.pending()
                                    || !w.is_visible() || !w.is_window_active()
                                    || e.edit.as_ref().is_none_or(|edit| edit.recovery_text().is_some())
                                    || e.keys.composing(&e.input,w,cx) {return;}
                                let input=e.input.clone();
                                let field=input.read(cx);
                                if field.has_multiple_selections() {return;}
                                let hit=adjacent_literal(field.value().as_ref(),field.selected_range(),next,e.find_insensitive,e.find_whole_word);
                                if let Some(hit)=hit {
                                    input.update(cx,|field,cx|{field.set_selected_range(hit,cx);field.focus(w,cx);});
                                }
                            }))
                    })));
                panel=panel.child("Replace the selected text in the draft. An empty replacement deletes it. Review before applying; undo is available in the editor.")
                    .child(Input::new(&e.replacement).aria_label("Replacement text").disabled(pending||blocked||recovery))
                    .child(Button::new("ordinary.document.project.edit.replace")
                        .label(if e.replacement_review.is_some() {"Confirm replace selected text"} else {"Review replace selected text"})
                        .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                            if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                            let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                            if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                                || e.edit.as_ref().is_none_or(|edit| edit.recovery_text().is_some())
                                || e.keys.composing(&e.input,w,cx)
                                || e.replacement.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                            let field=e.input.read(cx);
                            if field.has_multiple_selections() {return;}
                            let range=field.selected_range();
                            if range.is_empty() || field.value().get(range.clone()).is_none() {return;}
                            let replacement=e.replacement.read(cx).value().to_string();
                            if replacement.len()>4096 {return;}
                            if e.replacement_review.as_ref()!=Some(&(range.clone(),replacement.clone())) {
                                e.replacement_all_review=None; e.typed_all_review=None; e.replacement_review=Some((range,replacement)); cx.notify(); return;
                            }
                            e.replacement_review=None;
                            let input=e.input.clone();
                            input.update(cx,|i,cx|{i.replace(replacement,w,cx);i.focus(w,cx);});
                            cx.notify();
                        })));
                let replacement_current=e.replacement.read(cx).value();
                let current_selection=e.input.read(cx).selected_range();
                let reviewed=e.replacement_all_review.as_ref().filter(|(range,replacement,_,_,_)|
                    !e.input.read(cx).has_multiple_selections() && *range==current_selection
                        && replacement.as_str()==replacement_current.as_ref() && value.get(range.clone()).is_some());
                if let Some((range,replacement,count,first,last)) = reviewed {
                    if let Some(selected)=value.get(range.clone()) {
                        panel=panel.child(format!("Review: replace {count} non-overlapping matches, from line {first} through line {last}. Confirm to apply; save still requires a separate review."))
                            .child("Representative selected match and replacement (whitespace shown as escapes; long text truncated):")
                            .child(format!("Selected: {}",replacement_preview(selected)))
                            .child(format!("Replacement: {}",replacement_preview(replacement)));
                    }
                } else if e.replacement_all_review.is_some() {
                    panel=panel.child("Selection or replacement changed. Review the new replacement before confirming.");
                }
                if let Some(status)=e.replacement_all_status { panel=panel.child(div().id("ordinary.document.project.edit.replace-all.status").role(Role::Status).child(status)); }
                panel=panel.child(Button::new("ordinary.document.project.edit.replace-all")
                    .label(if reviewed.is_some() {"Confirm replace all in draft"} else {"Review replace all in draft"})
                    .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx)
                            || e.replacement.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        let field=e.input.read(cx);
                        if field.has_multiple_selections() {return;}
                        let range=field.selected_range();
                        let replacement=e.replacement.read(cx).value().to_string();
                        let Some((proposed,count,first,last))=replace_literal_all(field.value().as_ref(),range.clone(),&replacement,e.find_insensitive,e.find_whole_word) else {
                            e.replacement_all_review=None;
                            e.replacement_all_status=Some("Select a nonempty match. The draft and result must each fit 1 MiB, and replacement text 4 KiB.");
                            cx.notify(); return;
                        };
                        if proposed == field.value().as_ref() {
                            e.replacement_all_review=None; e.replacement_all_status=Some("No changes: the replacements leave the draft unchanged."); cx.notify(); return;
                        }
                        if e.replacement_all_review.as_ref()!=Some(&(range.clone(),replacement.clone(),count,first,last)) {
                            e.replacement_review=None; e.typed_all_review=None; e.replacement_all_status=None;
                            e.replacement_all_review=Some((range,replacement,count,first,last)); cx.notify(); return;
                        }
                        e.replacement_all_review=None;
                        e.replacement_all_status=Some("Replacement applied to the draft. Use the editor's Undo command to reverse it before saving.");
                        let input=e.input.clone();
                        input.update(cx,|i,cx|{i.replace_all(proposed,w,cx);i.focus(w,cx);});
                        cx.notify();
                    })));
                let typed_query=e.search.read(cx).value();
                let typed_replacement=e.replacement.read(cx).value();
                let typed_review=e.typed_all_review.as_ref().filter(|(query,replacement,_,_,_)|
                    query.as_str()==typed_query.as_ref() && replacement.as_str()==typed_replacement.as_ref()
                        && !e.input.read(cx).has_multiple_selections());
                if let Some((query,replacement,count,first,last))=typed_review {
                    panel=panel.child(format!("Review typed search: replace {count} non-overlapping matches, from line {first} through line {last}. Confirm to apply; save still requires a separate review."))
                        .child("Search and replacement (whitespace shown as escapes; long text truncated):")
                        .child(format!("Search: {}",replacement_preview(query)))
                        .child(format!("Replacement: {}",replacement_preview(replacement)));
                } else if e.typed_all_review.is_some() {
                    panel=panel.child("Search, replacement or selection changed. Review again before confirming.");
                }
                if let Some(status)=e.typed_all_status {panel=panel.child(div().id("ordinary.document.project.edit.typed-all.status").role(Role::Status).child(status));}
                panel=panel.child(Button::new("ordinary.document.project.edit.typed-all")
                    .label(if typed_review.is_some() {"Confirm replace typed matches"} else {"Review replace typed matches"})
                    .on_activate(pending||blocked||recovery,cx.listener(move |this,_,w,cx| {
                        if this.project_text_frame(frame,cx).is_none_or(|e|!e.current(this)) {return;}
                        let Some(e)=this.project_text_frame_mut(frame,cx) else{return;};
                        if e.blocked || e.review.is_some() || e.keys.pending() || !w.is_visible() || !w.is_window_active()
                            || e.edit.as_ref().is_none_or(|edit|edit.recovery_text().is_some())
                            || e.keys.composing(&e.input,w,cx)
                            || e.search.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())
                            || e.replacement.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        let field=e.input.read(cx);
                        if field.has_multiple_selections() {e.typed_all_review=None; e.typed_all_status=Some("Close extra selections before replacing.");cx.notify();return;}
                        let query=e.search.read(cx).value().to_string();
                        let replacement=e.replacement.read(cx).value().to_string();
                        let Some((proposed,count,first,last))=replace_typed_literal_all(field.value().as_ref(),&query,&replacement,e.find_insensitive,e.find_whole_word) else {
                            e.typed_all_review=None; e.typed_all_status=Some("Enter a matching literal. Draft and result must each fit 1 MiB; search and replacement must each fit 4 KiB.");cx.notify();return;
                        };
                        if proposed==field.value().as_ref() {
                            e.typed_all_review=None; e.typed_all_status=Some("No changes: the replacements leave the draft unchanged.");cx.notify();return;
                        }
                        if e.typed_all_review.as_ref()!=Some(&(query.clone(),replacement.clone(),count,first,last)) {
                            e.replacement_review=None; e.replacement_all_review=None; e.typed_all_status=None;
                            e.typed_all_review=Some((query,replacement,count,first,last));cx.notify();return;
                        }
                        e.typed_all_review=None;
                        e.typed_all_status=Some("Replacement applied to the draft. Use the editor's Undo command to reverse it before saving.");
                        let input=e.input.clone();
                        input.update(cx,|i,cx|{i.replace_all(proposed,w,cx);i.focus(w,cx);});cx.notify();
                    })));
                panel=panel.child(div().id("ordinary.document.project.edit.field").flex_1().min_h(px(112.)).overflow_y_scroll()
                    .child(e.keys.container().child(Textarea::new(&e.input).aria_label("Project text draft")
                        .accessibility_id("ordinary.document.project.edit.text").readonly(pending||blocked||recovery))))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(Button::new("ordinary.document.project.edit.review").label(if checkout.is_some() {"Review checkout working file changes"} else {"Review changes"})
                            .on_activate(pending||blocked||recovery||!changed||value.len()>65536,cx.listener(move|this,_,w,cx|this.review_project_text(frame,false,w,cx))))
                        .child(Button::new("ordinary.document.project.edit.undo").label("Review undo")
                            .on_activate(pending||blocked||recovery||changed||edit.undo_text().is_none(),cx.listener(move|this,_,w,cx|this.review_project_text(frame,true,w,cx))))
                        .child(Button::new("ordinary.document.project.edit.finish").label("Finish editing")
                            .on_activate(pending||blocked||changed,cx.listener(move|this,_,w,cx|this.finish_project_text(frame,false,w,cx))))
                        .child(Button::new("ordinary.document.project.edit.discard").label(if e.draft_discard==Some(frame.draft) {"Confirm discard editor draft"} else {"Discard editor draft"})
                            .on_activate(pending||(!changed&&!blocked),cx.listener(move|this,_,w,cx|this.finish_project_text(frame,true,w,cx)))));
            }
        } else {
            panel=panel.child("Saving the exact reviewed text. Wait for the result.");
        }
        if e.review.is_none() && e.current(self) && e.edit.is_some() {
            panel=panel.child(if value.len()>1024*1024 {
                "Text copies are limited to 1 MiB. Use Copy editor text to keep this larger draft."
            } else {
                "Save a separate, unencrypted UTF-8 text file with LF line endings. The draft stays open."
            })
                .child(Button::new("ordinary.document.project.edit.save-copy").label("Save draft as new .txt file")
                    .on_activate(pending||value.len()>1024*1024,cx.listener(move|this,_,w,cx|{
                        let Some(e)=this.project_text_frame(frame,cx) else{return;};
                        if !e.current(this)||e.keys.pending()||e.keys.composing(&e.input,w,cx){return;}
                        let text=e.input.read(cx).value().to_string();
                        this.save_project_text_copy(text,move|v,cx|{
                            v.document_viewer.as_ref().filter(|doc|doc.serial==frame.serial)
                                .and_then(|doc|doc.text_edit.as_ref())
                                .is_some_and(|e|e.id==frame.editor && e.generation==frame.generation &&
                                    e.current(v) && e.review.is_none() &&
                                    <[u8;32]>::from(Sha256::digest(e.input.read(cx).value().as_bytes()))==frame.draft)
                        },w,cx);
                    })));
        }
        panel=panel.child(Button::new("ordinary.document.project.edit.copy").label("Copy editor text")
            .on_activate(pending,cx.listener(move|this,_,_,cx|{
                if let Some(e)=this.project_text_frame(frame,cx){
                    cx.write_to_clipboard(ClipboardItem::new_string(e.input.read(cx).value().to_string()));
                }
            })));
        panel.into_any_element()
    }
}
