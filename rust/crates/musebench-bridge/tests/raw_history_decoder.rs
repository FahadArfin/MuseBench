//! Synthetic raw-frame contract tests; no actor, source owner or native authority.
use musebench_bridge::{FrameDecoder, HostError};
use serde_json::{json, Value};
use zeroize::Zeroizing;

// Tests-first unavailable seam. A later inherent FrameDecoder::push_one with this
// exact signature takes precedence. This fallback never parses or grants authority.
trait RawFrameUnavailable {
    fn push_one(
        &mut self,
        input: &mut &[u8],
    ) -> Result<Option<(Zeroizing<Vec<u8>>, Value)>, HostError>;
}
impl RawFrameUnavailable for FrameDecoder {
    fn push_one(
        &mut self,
        _input: &mut &[u8],
    ) -> Result<Option<(Zeroizing<Vec<u8>>, Value)>, HostError> {
        Err(HostError::Rejected)
    }
}
fn framed(body: &[u8]) -> Vec<u8> {
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(body);
    frame
}
#[test]
fn legacy_push_discards_the_whole_mixed_batch_when_a_later_frame_is_invalid() {
    let mut d = FrameDecoder::default();
    let mut batch = framed(br#"{"kind":"first","value":1}"#);
    batch.extend(framed(b"{\"kind\":"));
    assert!(
        d.push(&batch).is_err(),
        "the successful earlier Value must not escape an erroneous batch"
    );
    assert!(d.push(&framed(br#"{"kind":"later"}"#)).is_err());
    assert!(d.finish().is_err());
}
#[test]
fn raw_one_frame_exposes_exact_input_before_json_duplicate_collapse() {
    let body=br#"{"kind":"history.native.invalidated","cause":{"kind":"history-retry","kind":"history-retry"}}"#;
    let frame = framed(body);
    let mut rest = frame.as_slice();
    let mut d = FrameDecoder::default();
    let (raw, value) = d.push_one(&mut rest).unwrap().unwrap();
    assert_eq!(raw.as_slice(), body);
    assert_eq!(value["kind"], "history.native.invalidated");
    assert!(rest.is_empty());
    assert!(d.finish().is_ok());
}
#[test]
fn raw_one_frame_handles_split_header_and_body_without_losing_bytes() {
    let body = br#"{"kind":"history.native.invalidated","sourceSerial":"1"}"#;
    let bytes = framed(body);
    let mut d = FrameDecoder::default();
    for chunk in [&bytes[..2], &bytes[2..7]] {
        let mut rest = chunk;
        assert!(d.push_one(&mut rest).unwrap().is_none());
        assert!(rest.is_empty());
    }
    let mut rest = &bytes[7..];
    let (raw, value) = d.push_one(&mut rest).unwrap().unwrap();
    assert_eq!(raw.as_slice(), body);
    assert_eq!(value["sourceSerial"], "1");
    assert!(rest.is_empty());
    assert!(d.finish().is_ok());
}
#[test]
fn raw_one_frame_leaves_later_frames_unconsumed_for_explicit_actor_decision() {
    let mut bytes = framed(br#"{"kind":"one"}"#);
    bytes.extend(framed(br#"{"kind":"two"}"#));
    let mut rest = bytes.as_slice();
    let mut d = FrameDecoder::default();
    let (_, first) = d.push_one(&mut rest).unwrap().unwrap();
    assert_eq!(first, json!({"kind":"one"}));
    assert!(!rest.is_empty());
    let (_, second) = d.push_one(&mut rest).unwrap().unwrap();
    assert_eq!(second, json!({"kind":"two"}));
    assert!(rest.is_empty());
    assert!(d.finish().is_ok());
}
#[test]
fn raw_one_frame_errors_on_bad_length_utf8_and_truncated_eof() {
    for bytes in [
        vec![0, 0, 0, 0],
        (1_048_577u32).to_le_bytes().to_vec(),
        framed(&[0xff]),
    ] {
        let mut d = FrameDecoder::default();
        let mut rest = bytes.as_slice();
        assert!(d.push_one(&mut rest).is_err());
        assert!(d.finish().is_err());
    }
    let frame = framed(br#"{"kind":"partial"}"#);
    let mut rest = &frame[..frame.len() - 1];
    let mut d = FrameDecoder::default();
    assert!(d.push_one(&mut rest).unwrap().is_none());
    assert!(d.finish().is_err());
}
