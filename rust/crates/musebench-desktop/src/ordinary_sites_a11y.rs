//! A bounded syntactic check, not a rendered accessibility or conformance audit.
use html5ever::tokenizer::{BufferQueue, EndTag, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::{Rawtext, Rcdata, ScriptData}};
use std::{cell::RefCell, collections::BTreeSet};

pub(super) const LIMIT: usize = 256 * 1024;
#[derive(Default)]
pub(super) struct Report {
    pub missing_alt: usize,
    pub lines: Vec<u64>,
    pub parse_errors: bool,
    pub has_language: bool,
    pub has_title: bool,
    pub duplicate_ids: usize,
    pub duplicate_lines: Vec<u64>,
    pub id_limit_reached: bool,
}
#[derive(Default)]
struct State {
    report: Report,
    ids: BTreeSet<String>,
    title: bool,
    template_depth: usize,
    stopped: bool,
}
#[derive(Default)]
struct Sink(RefCell<State>);
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<()> {
        let mut state=self.0.borrow_mut();
        if state.stopped { return TokenSinkResult::Continue; }
        match token {
            Token::TagToken(tag) if tag.kind == StartTag => {
                let name: &str = &tag.name;
                if name == "template" { state.template_depth += 1; }
                if state.template_depth == 0 {
                    if name == "img" && !tag.attrs.iter().any(|a| &*a.name.local == "alt") {
                        state.report.missing_alt += 1;
                        if state.report.lines.len() < 20 { state.report.lines.push(line.max(1)); }
                    }
                    if name == "html" && tag.attrs.iter().any(|a| &*a.name.local == "lang" && !a.value.trim().is_empty()) {
                        state.report.has_language = true;
                    }
                    if name == "title" { state.title = true; }
                    if let Some(id) = tag.attrs.iter().find(|a| &*a.name.local == "id").map(|a| a.value.to_string()).filter(|id| !id.is_empty()) {
                        if state.ids.contains(&id) {
                            state.report.duplicate_ids += 1;
                            if state.report.duplicate_lines.len() < 20 { state.report.duplicate_lines.push(line.max(1)); }
                        } else if state.ids.len() < 2048 && id.len() <= 1024 {
                            state.ids.insert(id);
                        } else { state.report.id_limit_reached = true; }
                    }
                }
                match name {
                    "plaintext" => { state.report.parse_errors = true; state.stopped = true; }
                    // Whether noscript content is parsed depends on scripting
                    // mode; do not present its contents as definite findings.
                    "noscript" => { state.report.parse_errors = true; return TokenSinkResult::RawData(Rawtext); }
                    "script" => return TokenSinkResult::RawData(ScriptData),
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" => return TokenSinkResult::RawData(Rawtext),
                    "title" | "textarea" => return TokenSinkResult::RawData(Rcdata),
                    _ => (),
                }
            }
            Token::TagToken(tag) if tag.kind == EndTag => {
                if &*tag.name == "template" { state.template_depth=state.template_depth.saturating_sub(1); }
                if &*tag.name == "title" { state.title=false; }
            }
            Token::CharacterTokens(text) if state.title && state.template_depth == 0 && !text.trim().is_empty() => {
                state.report.has_title=true;
            }
            Token::ParseError(_) | Token::NullCharacterToken => state.report.parse_errors = true,
            _ => (),
        }
        TokenSinkResult::Continue
    }
}
pub(super) fn inspect(html: &str) -> Option<Report> {
    if html.len() > LIMIT { return None; }
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(Sink::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut state = tokenizer.sink.0.into_inner();
    if !input.is_empty() || state.template_depth != 0 { state.report.parse_errors = true; }
    let report = state.report;
    Some(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn document_checks_ignore_comments_scripts_and_templates() {
        let report=inspect(r#"<html lang="en"><head><title>Welcome</title></head><body><div id=x></div><p id=x></p><!-- <i id=x> --><script>"<img><div id=x>"</script><template><img><b id=x></template></body></html>"#).unwrap();
        assert!(report.has_language && report.has_title);
        assert_eq!(report.duplicate_ids, 1);
        assert_eq!(report.missing_alt, 0);
        let blank=inspect("<html lang=' '><title>  </title></html>").unwrap();
        assert!(!blank.has_language && !blank.has_title);
        let repeated=inspect(&"<i id=x>".repeat(30)).unwrap();
        assert_eq!(repeated.duplicate_ids, 29);
        assert_eq!(repeated.duplicate_lines.len(), 20);
        assert!(inspect("<plaintext><img>").unwrap().parse_errors);
        let uncertain=inspect("<noscript><img></noscript><img alt='ok'>").unwrap();
        assert!(uncertain.parse_errors);
        assert_eq!(uncertain.missing_alt,0);
    }
    #[::core::prelude::v1::test]
    fn missing_alt_is_bounded_and_script_text_is_not_markup() {
        let report = inspect(r#"<img src='a'><img alt='' src='b'><script>"<img src=x>"</script>"#).unwrap();
        assert_eq!(report.missing_alt, 1);
        assert_eq!(report.lines.len(), 1);
        let many = inspect(&"<img>".repeat(30)).unwrap();
        assert_eq!(many.missing_alt, 30);
        assert_eq!(many.lines.len(), 20);
        assert!(inspect(&" ".repeat(LIMIT + 1)).is_none());
    }

    #[::core::prelude::v1::test]
    fn incomplete_scan_reports_tokenizer_and_id_limits() {
        // The caller treats None as an incomplete check and clears its prior review.
        assert!(inspect(&" ".repeat(LIMIT)).is_some());
        assert!(inspect(&" ".repeat(LIMIT + 1)).is_none());
        let unterminated = inspect("<template><img>").unwrap();
        assert!(unterminated.parse_errors);
        assert_eq!(unterminated.missing_alt, 0);
        let ids = (0..2048).map(|i| format!("<i id='id{i}'></i>")).collect::<String>();
        let full = inspect(&ids).unwrap();
        assert!(!full.id_limit_reached);
        let overflow = inspect(&format!("{ids}<i id='extra'></i><i id='id0'></i>")).unwrap();
        assert!(overflow.id_limit_reached);
        assert_eq!(overflow.duplicate_ids, 1);
        let long_id = inspect(&format!("<i id='{}'></i>", "x".repeat(1025))).unwrap();
        assert!(long_id.id_limit_reached);
    }
}
