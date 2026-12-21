use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::borrow::Cow;
use std::cell::RefCell;
use wry_html::tokenizer::{BufferQueue, Token, TokenSink, TokenSinkResult, Tokenizer};

fn collect_text(node: &Handle, text: &mut String) {
    if let NodeData::Text { contents } = &node.data {
        text.push_str(&contents.borrow());
    }
    for child in node.children.borrow().iter() {
        collect_text(child, text);
    }
}

#[test]
fn html_and_xml_decode_entities_and_retain_parser_diagnostics() {
    for exact in [false, true] {
        let mut opts = html5ever::ParseOpts::default();
        opts.tokenizer.exact_errors = exact;
        opts.tree_builder.exact_errors = exact;
        let dom = html5ever::parse_document(RcDom::default(), opts)
            .one("<!doctype html><p>Muse &amp; &#x1f3b5; &#0;</p>");
        let mut text = String::new();
        collect_text(&dom.document, &mut text);
        assert_eq!(text, "Muse & 🎵 �");
        assert!(dom.errors.iter().any(|e| match (exact, e) {
            (true, Cow::Owned(s)) => s.contains("0x000000"),
            (false, Cow::Borrowed(s)) => *s == "Invalid numeric character reference",
            _ => false,
        }));
    }
    let doc = xml5ever::driver::parse_document(RcDom::default(), Default::default())
        .one("<entry>café &amp; &#x1f3b5;</entry>");
    let mut text = String::new();
    collect_text(&doc.document, &mut text);
    assert_eq!(text, "café & 🎵");
    assert!(doc.errors.is_empty());
}

#[derive(Default)]
struct TokenText(RefCell<String>);

impl TokenSink for TokenText {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        if let Token::CharacterTokens(text) = token {
            self.0.borrow_mut().push_str(&text);
        }
        TokenSinkResult::Continue
    }
}

#[test]
fn wry_parser_handles_an_entity_split_between_chunks() {
    let parser = Tokenizer::new(TokenText::default(), Default::default());
    let queue = BufferQueue::default();
    for part in ["<p>Wry &am", "p; GPUI</p>"] {
        queue.push_back(part.into());
        let _ = parser.feed(&queue);
    }
    parser.end();
    assert_eq!(&*parser.sink.0.borrow(), "Wry & GPUI");
}

#[test]
fn utf8_consumers_accept_complete_characters_and_reject_invalid_sequences() {
    use futf::{classify, Meaning};
    use tendril::{fmt, ByteTendril, StrTendril};
    let music = "🎵";
    assert_eq!(
        classify(music.as_bytes(), 2).unwrap().meaning,
        Meaning::Whole('🎵')
    );
    assert!(classify(&[0xff], 0).is_none());
    assert!(classify(&[0xf0, 0x28, 0x8c, 0xbc], 0).is_none());
    assert!(ByteTendril::from_slice(&[0xff])
        .try_reinterpret::<fmt::WTF8>()
        .is_err());
    let mixed = StrTendril::from_slice("a🎵z");
    assert_eq!(&*mixed.try_subtendril(1, 4).unwrap(), music);
    assert!(mixed.try_subtendril(1, 3).is_err());
}

mac::test_eq!(
    expression_macro_keeps_precedence,
    mac::_tt_as_expr_hack!(2 + 5) * 3,
    21
);
