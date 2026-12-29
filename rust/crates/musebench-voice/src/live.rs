//! Opt-in probe. Only synthetic wav fixtures are sent; no browser identity is used.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

#[tokio::test]
#[ignore = "paid Meta voice service; requires explicit synthetic fixtures"]
async fn paid_voice_relay() {
    let mut state = fixture();
    let raw = std::fs::read_to_string(std::env::var_os("MB_TEST_KEY_FILE").unwrap()).unwrap();
    state.provider_key = raw.trim_start_matches('\u{feff}').trim().into();
    assert!(state.provider_key.starts_with("LLM_"));
    let headers = login(&state, "test-user").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let wav = |name| {
        let mut bytes = std::fs::read(std::env::var_os(name).unwrap()).unwrap();
        assert!((46..=480044).contains(&bytes.len()) && bytes[..4] == *b"RIFF");
        // Windows speech fixtures add a 2-byte empty extension. The desktop
        // re-encodes PCM with the standard 44-byte header for finalization.
        if bytes[16..20] == 18u32.to_le_bytes() && bytes[36..38] == [0, 0] {
            bytes.drain(36..38);
            bytes[16..20].copy_from_slice(&16u32.to_le_bytes());
            let size = bytes.len() as u32 - 8;
            bytes[4..8].copy_from_slice(&size.to_le_bytes());
        }
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(bytes[24..28], 24000u32.to_le_bytes());
        bytes
    };
    let recording = wav("MB_TEST_WAV");
    let question = wav("MB_TEST_CALL_WAV");
    let pcm = json!({"type":"audio/pcm","rate":24000});
    for voice in [false, true] {
        let path = if voice { "voice" } else { "asr" };
        let mut req = format!("ws://{addr}/v1/{path}/realtime")
            .into_client_request()
            .unwrap();
        req.headers_mut().extend(headers.clone());
        let (mut ws, _) = connect_async(req).await.unwrap();
        let init = if voice {
            json!({"model":"muse-realtime-voice-1.0","session":{"instructions":"Answer briefly in English.",
 "audio":{"input":{"format":pcm,"turn_detection":{"create_response":true,"vad_settings":{"type":"native_vad","endpointing_delay_ms":600}}},"output":{"voice":"jade","format":pcm}}}})
        } else {
            json!({"model":"muse-voice-transcribe-1.0","mode":"PUSH_TO_TALK","partialMode":"CUMULATIVE","emitAudioProgress":false,"audioEncoding":"PCM_24KHZ"})
        };
        ws.send(Message::text(init.to_string())).await.unwrap();
        let ack = tokio::time::timeout(Duration::from_secs(15), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let ack: Value = serde_json::from_str(ack.to_text().unwrap()).unwrap();
        assert!(if voice {
            ack["type"] == "session.created"
        } else {
            ack["sessionId"].is_string()
        });
        let audio = if voice { &question } else { &recording };
        for (i, c) in audio[44..]
            .chunks(3840)
            .chain(std::iter::repeat_n(&[0u8; 3840][..], 14))
            .enumerate()
        {
            let msg = if voice {
                Message::text(json!({"event_id":format!("e{i}"),"type":"input_audio_buffer.append","message":{"type":"input_audio_buffer.append","audio":STANDARD.encode(c)}}).to_string())
            } else {
                Message::binary(c.to_vec())
            };
            ws.send(msg).await.unwrap();
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        if !voice {
            ws.send(Message::text(r#"{"type":"endStream"}"#))
                .await
                .unwrap()
        }
        let ok = tokio::time::timeout(Duration::from_secs(20), async {
            let mut spoken = false;
            let mut caption = String::new();
            while let Some(Ok(Message::Text(t))) = ws.next().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                if !voice
                    && v["transcript"]
                        .as_str()
                        .is_some_and(|s| s.to_lowercase().contains("blue"))
                {
                    return true;
                }
                if v["type"] == "response.output_audio.delta" {
                    spoken |= v["message"]["delta"]
                        .as_str()
                        .is_some_and(|s| s.len() > 100)
                }
                if v["type"] == "response.output_audio_transcript.delta" {
                    caption.push_str(v["message"]["delta"].as_str().unwrap_or_default());
                }
                if spoken && (caption.contains('4') || caption.to_lowercase().contains("four")) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(ok, "missing {path} result");
        let _ = ws.close(None).await;
        println!("{path} streaming verified");
    }
    let form = reqwest::multipart::Form::new()
        .text(
            "request",
            json!({"model":"muse-voice-transcribe-1.0","mode":"ENDPOINTING","audioEncoding":"WAV"})
                .to_string(),
        )
        .part(
            "audio",
            reqwest::multipart::Part::bytes(recording).file_name("test.wav"),
        );
    let res = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap()
        .post(format!("http://{addr}/v1/asr/transcribe"))
        .headers(headers)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert!(
        res.status().is_success(),
        "recording status {}",
        res.status()
    );
    let v: Value = res.json().await.unwrap();
    assert!(v["turns"].to_string().to_lowercase().contains("button"));
    task.abort();
}
