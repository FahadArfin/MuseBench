//! Local Muse Voice input/output checks and atomic transcript acceptance.
use super::{
    document::js_whitespace,
    json::{js_round, utf16_len},
    video::validate_captions,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone)]
pub struct CaptionImport {
    pub item: String,
    pub revision: u64,
    pub job: String,
    pub asset: String,
    pub offset: u64,
    pub turns: Vec<Value>,
}
impl std::fmt::Debug for CaptionImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaptionImport").field("count", &self.turns.len()).finish_non_exhaustive()
    }
}

const REFERENCE: &str = "INVALID_REFERENCE";
const OUTPUT: &str = "INVALID_OUTPUT";
const TRANSCRIPT: &str = "INVALID_TRANSCRIPT";
const MAX_TURNS: usize = 10_000;
const MAX_SECONDS: f64 = 600.0;

/// Sum the audio payloads only. RIFF extensions and odd-size padding aren't samples.
pub fn validate_wav(bytes: &[u8]) -> Result<f64, &'static str> {
    let word = |p: usize| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
    if !(44..=31 * 1024 * 1024).contains(&bytes.len())
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || word(4) as usize != bytes.len() - 8
    {
        return Err(REFERENCE);
    }
    let (mut rate, mut data, mut p) = (0, 0usize, 12);
    while p + 8 <= bytes.len() {
        let size = word(p + 4) as usize;
        let remaining = bytes.len() - p - 8;
        if size > remaining || size % 2 > remaining - size {
            return Err(REFERENCE);
        }
        match &bytes[p..p + 4] {
            b"fmt " => {
                if size < 16
                    || &bytes[p + 8..p + 12] != b"\x01\0\x01\0"
                    || &bytes[p + 20..p + 24] != b"\x02\0\x10\0"
                {
                    return Err(REFERENCE);
                }
                rate = word(p + 12);
                if !matches!(rate, 16_000 | 24_000) || word(p + 16) != rate * 2 {
                    return Err(REFERENCE);
                }
            }
            b"data" => data += size,
            _ => {}
        }
        p += 8 + size + size % 2;
    }
    if p != bytes.len() || rate == 0 || data == 0 || data % 2 != 0 {
        return Err(REFERENCE);
    }
    let seconds = data as f64 / f64::from(rate * 2);
    (seconds <= MAX_SECONDS).then_some(seconds).ok_or(REFERENCE)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    session_id: String,
    audio_duration_ms: f64,
    turns: Vec<Turn>,
    // Require a JSON object. Plain derived structs also accept positional arrays.
    #[serde(flatten)]
    _other: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    start_ms: f64,
    end_ms: f64,
    transcript: String,
    // Require a JSON object. Plain derived structs also accept positional arrays.
    #[serde(flatten)]
    _other: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

fn valid_text(text: &str) -> bool {
    utf16_len(text) <= 4000 && !text.trim_matches(js_whitespace).is_empty()
}

pub fn parse_response(bytes: &[u8]) -> Result<(String, Vec<Value>), &'static str> {
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(OUTPUT);
    }
    let response: Response = serde_json::from_slice(bytes).map_err(|_| OUTPUT)?;
    if response.session_id.is_empty()
        || utf16_len(&response.session_id) > 256
        || !(response.audio_duration_ms > 0.0 && response.audio_duration_ms <= MAX_SECONDS * 1000.0)
        || response.turns.len() > MAX_TURNS
    {
        return Err(OUTPUT);
    }
    let mut turns = Vec::with_capacity(response.turns.len());
    for t in response.turns {
        if !valid_text(&t.transcript)
            || !(0.0 <= t.start_ms
                && t.start_ms < t.end_ms
                && t.end_ms <= response.audio_duration_ms)
        {
            return Err(OUTPUT);
        }
        turns.push(json!({
            "start":t.start_ms / 1000.0, "end":t.end_ms / 1000.0, "text":t.transcript
        }));
    }
    Ok((response.session_id, turns))
}

/// The caller checks the job's item, revision and completion before committing.
/// Keep prior edits and reject duplicate job IDs or zero-length rounded cues atomically.
pub fn apply_job(
    doc: &mut Value,
    turns: &[Value],
    job_id: &str,
    offset: u64,
) -> Result<(), &'static str> {
    if doc["kind"] != "video"
        || job_id.is_empty()
        || utf16_len(job_id) > 198
        || offset > i32::MAX as u64
        || turns.len() > MAX_TURNS
    {
        return Err(TRANSCRIPT);
    }
    let data = &doc["data"];
    let timebase = data["timebase"]
        .as_f64()
        .filter(|n| n.fract() == 0.0 && (1.0..=1_000_000.0).contains(n))
        .ok_or(TRANSCRIPT)?;
    let existing = data["captions"].as_array().ok_or(TRANSCRIPT)?;
    if existing.len() > MAX_TURNS - turns.len() {
        return Err(TRANSCRIPT);
    }
    let tick = |seconds: f64| offset + js_round(seconds * timebase) as u64;
    let mut captions = existing.clone();
    for (index, turn) in turns.iter().enumerate() {
        let start = turn["start"].as_f64().ok_or(TRANSCRIPT)?;
        let end = turn["end"].as_f64().ok_or(TRANSCRIPT)?;
        let text = turn["text"].as_str().ok_or(TRANSCRIPT)?;
        if !(0.0 <= start && start < end && end <= MAX_SECONDS) || !valid_text(text) {
            return Err(TRANSCRIPT);
        }
        captions.push(json!({
            "id":format!("{job_id}-{index}"), "start":tick(start), "end":tick(end), "text":text,
            "style":{"fontSize":42,"color":"#ffffff","background":"#000000","position":"bottom","safeArea":0.08}
        }));
    }
    doc["data"]["captions"] = validate_captions(&Value::Array(captions)).map_err(|_| TRANSCRIPT)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_pcm_mono_and_counts_samples() {
        let mut wav = b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x02\0\0\0\0\0".to_vec();
        assert_eq!(validate_wav(&wav), Ok(1.0 / 16000.0));
        wav[22] = 2;
        assert_eq!(validate_wav(&wav), Err(REFERENCE));
    }

    #[test]
    fn rejects_truncated_chunk_padding_and_trailing_bytes() {
        let base = b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        let mut wav = base.to_vec();
        wav.extend_from_slice(b"JUNK\x01\0\0\0x");
        let len = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&len.to_le_bytes());
        assert_eq!(validate_wav(&wav), Err(REFERENCE));
        wav.push(0);
        let len = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&len.to_le_bytes());
        assert!(validate_wav(&wav).is_ok());
        wav.push(0);
        let len = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&len.to_le_bytes());
        assert_eq!(validate_wav(&wav), Err(REFERENCE));
    }

    #[test]
    fn normalizes_then_appends_once_with_tick_offset() {
        let (id, turns) = parse_response(
            br#"{"sessionId":"remote","audioDurationMs":1000,
          "turns":[{"startMs":125,"endMs":500,"transcript":" Hi ","confidence":0.8}]}"#,
        )
        .unwrap();
        assert_eq!(id, "remote");
        let mut doc = json!({"kind":"video","data":{"timebase":100,"captions":[]}});
        apply_job(&mut doc, &turns, "first", 7).unwrap();
        apply_job(&mut doc, &turns, "second", 0).unwrap();
        let saved = doc.clone();
        let first = &saved["data"]["captions"][0];
        assert_eq!(first["id"], "first-0");
        assert_eq!(first["text"], " Hi ");
        assert_eq!(first["start"], 20);
        assert_eq!(first["end"], 57);
        assert_eq!(apply_job(&mut doc, &turns, "first", 7), Err(TRANSCRIPT));
        assert_eq!(doc, saved);
        assert!(
            parse_response(
                br#"{"sessionId":"remote","audioDurationMs":100,"turns":[[0,5,"bad"]]}"#
            )
            .is_err()
        );
    }
}
