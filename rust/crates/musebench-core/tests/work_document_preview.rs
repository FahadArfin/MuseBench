use musebench_core::work::document_preview::{from_snapshot, page_for_block};
use serde_json::{Value, json};

const SOURCE: &[u8] = include_bytes!(
    "../../../../test/fixtures/rust-work-golden-supported-v2/projects/document.json"
);
const ID: &str = "8376e721-6f65-4a61-8079-533bad8cf79e";

#[test]
fn original_document_text_and_editable_rows_keep_their_saved_positions() {
    let page = from_snapshot(SOURCE, ID, 0, 0, 0).unwrap();
    assert_eq!(
        page.text,
        "Golden source café\n\nItem | Amount\nSynthetic | 42"
    );
    assert_eq!(
        serde_json::to_value(page.editable).unwrap(),
        json!([{"blockId":"paragraph", "text":"Golden source café", "position":1}])
    );
    assert!(!page.more_text && !page.more_paragraphs);
    assert!(from_snapshot(SOURCE, "other", 0, 0, 0).is_none());
    assert!(from_snapshot(SOURCE, ID, 1, 0, 0).is_none());
    assert!(from_snapshot(SOURCE, ID, 0, 1, 0).is_none());
    assert!(from_snapshot(SOURCE, ID, 0, 0, 1).is_none());
}

#[test]
fn utf8_pages_reassemble_and_editable_rows_skip_rich_content() {
    let mut doc: Value = serde_json::from_slice(SOURCE).unwrap();
    let long = "x".repeat(49_998) + "🧭終";
    let data = &mut doc["data"];
    data["page"]["footer"] = json!("Finish");
    let blocks = data["blocks"].as_array_mut().unwrap();
    blocks[0]["runs"] = json!([{"text":long}]);
    blocks.push(json!({"type":"paragraph","id":"rich","runs":[{"text":"styled","italic":true},{"text":" text"}],"source":{"label":"Note","url":"https://example.test"}}));
    for i in 0..12 {
        blocks.push(
            json!({"type":"paragraph","id":format!("p-{i}"),"runs":[{"text":i.to_string()}]}),
        );
    }
    let buf = serde_json::to_vec(&doc).unwrap();
    let first = from_snapshot(&buf, ID, 0, 0, 0).unwrap();
    assert_eq!(first.text, "x".repeat(49_998));
    assert!(first.more_text && first.more_paragraphs);
    assert_eq!(first.editable.len(), 10);
    assert_eq!(first.editable[0].position, 4);
    assert_eq!(page_for_block(&buf, ID, 0, "paragraph"), Some(0));
    assert_eq!(page_for_block(&buf, ID, 0, "table"), Some(1));
    assert_eq!(page_for_block(&buf, "other", 0, "table"), None);
    assert_eq!(page_for_block(&buf, ID, 1, "table"), None);
    assert_eq!(page_for_block(&buf, ID, 0, "missing"), None);
    let second = from_snapshot(&buf, ID, 0, 1, 1).unwrap();
    assert!(second.text.starts_with(
        "🧭終\n\nItem | Amount\nSynthetic | 42\n\nstyled text\nSource: Note — https://example.test"
    ));
    assert!(second.text.ends_with("11\n\nFooter: Finish"));
    assert!(!second.more_text && !second.more_paragraphs);
    assert_eq!(second.editable[0].block_id, "p-10");
    assert_eq!(second.editable[0].position, 14);
}
