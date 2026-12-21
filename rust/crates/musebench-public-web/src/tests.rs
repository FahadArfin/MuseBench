use super::{http, mcp, text};
use serde_json::{json, Value};
use std::{
    future::Future,
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn run<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}
#[test]
fn html_entities_active_content_and_utf16_cutoffs_match_source() {
    let(title,body,shortened)=text::extract("İ<TITLE>T &amp; B</TITLE><style>private</style><p>Hello &lt;friend&gt; &#128512;</p><iframe>hidden</iframe>",true);
    assert_eq!(title, "\"T & B\"");
    assert_eq!(
        serde_json::from_str::<String>(&body).unwrap(),
        "İ Hello <friend> 😀"
    );
    assert!(!shortened);
    let (_, body, shortened) = text::extract(&("x".repeat(23999) + "🌙"), false);
    assert!(shortened);
    assert!(body.ends_with("\\ud83c\""));
    assert_eq!(
        text::extract(&"<title>".repeat(30000), true),
        ("null".into(), "\"\"".into(), false)
    );
}

#[test]
fn original_web_server_reads_bounded_html_via_real_http_and_fixed_headers() {
    run(async {
        let inputs = Arc::new(Mutex::new(Vec::new()));
        let calls = inputs.clone();
        let page=http::read_with("https://example.org/article#fragment".into(),move|url|{
            let calls=calls.clone();
            async move{
                let (wire,mut peer)=tokio::io::duplex(65536);
                let redirect=url.path()=="/article";
                let exchange=tokio::spawn(async move{
                    let mut header=Vec::new();let mut byte=[0u8;1];
                    while !header.ends_with(b"\r\n\r\n"){peer.read_exact(&mut byte).await.unwrap();header.push(byte[0]);assert!(header.len()<16384);}
                    calls.lock().unwrap().push(String::from_utf8(header).unwrap().to_ascii_lowercase());
                    if redirect{peer.write_all(b"HTTP/1.1 302 Found\r\nLocation: /final\r\nSet-Cookie: secret=never\r\nContent-Length: 0\r\n\r\n").await.unwrap();}
                    else{
                        let mut gzip=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::default());
                        gzip.write_all("<title>Test</title><p>Open 🌙</p><script>hidden</script>".as_bytes()).unwrap();
                        let bytes=gzip.finish().unwrap();
                        peer.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",bytes.len()).as_bytes()).await.unwrap();
                        peer.write_all(&bytes).await.unwrap();
                    }
                });
                let result=http::transact(&url,wire).await;
                exchange.await.unwrap();result
            }
        }).await.unwrap();
        let page: Value = serde_json::from_str(&page).unwrap();
        assert_eq!(page["requestedUrl"], "https://example.org/article");
        assert_eq!(page["sourceUrl"], "https://example.org/final");
        assert_eq!(page["text"], "Open 🌙");
        assert_eq!(page["title"], "Test");
        assert_eq!(page["notice"], crate::NOTICE);
        let calls = inputs.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for (row, path) in calls.iter().zip(["/article", "/final"]) {
            assert!(row.starts_with(&format!("get {path} http/1.1\r\n")));
            assert!(row.contains("host: example.org\r\n"));
            assert!(row.contains("accept-encoding: gzip, deflate, br\r\n"));
            assert!(!row.contains("authorization"));
            assert!(!row.contains("cookie"));
            assert!(!row.contains("proxy"));
        }
    });
}
#[test]
fn network_policy_rejects_private_mixed_dns_and_redirects_and_checks_offline_trust_roots() {
    let denied = [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.1.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "192.0.2.1",
        "192.88.99.1",
        "198.18.0.1",
        "255.255.255.255",
        "::1",
        "::ffff:93.184.216.34",
        "fc00::1",
        "fe80::1",
        "2001:db8::1",
        "2002:7f00:1::",
        "3fff:fff::1",
    ];
    for i in denied {
        assert!(http::reviewed([i.parse().unwrap()]).is_err(), "{i}");
    }
    assert!(http::reviewed([
        "93.184.216.34".parse().unwrap(),
        "127.0.0.1".parse().unwrap()
    ])
    .is_err());
    for url in [
        "file:///secret",
        "https://user:pass@example.org",
        "http://example.org:81",
        "https://example.org\\@localhost/",
        " http://example.org",
    ] {
        assert!(http::public_url(url).is_err());
    }
    assert!(http::TLS.is_ok());
    run(async {
        assert_eq!(
            http::read_page("http://2130706433/".into())
                .await
                .unwrap_err(),
            "PUBLIC_WEB_DESTINATION"
        );
        let err = http::read_with("https://example.org/".into(), |_| async {
            Ok(http::Hop::Redirect("http://example.org".into()))
        })
        .await
        .unwrap_err();
        assert_eq!(err, "PUBLIC_WEB_REDIRECT");
        assert_eq!(
            http::decode_body(
                "br",
                &[0x0b, 0x02, 0x80, b'h', b'e', b'l', b'l', b'o', 0x03]
            )
            .unwrap(),
            b"hello"
        );
        let mut bytes = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        bytes.write_all(&vec![b'a'; 2097153]).unwrap();
        assert_eq!(
            http::decode_body("gzip", &bytes.finish().unwrap()).unwrap_err(),
            "PUBLIC_WEB_BODY_LIMIT"
        );
    });
}
fn frame(id: Option<i32>, method: &str, params: Value) -> String {
    let mut v = json!({"jsonrpc":"2.0","method":method,"params":params});
    if let Some(id) = id {
        v["id"] = json!(id);
    }
    format!("{v}\n")
}
#[test]
fn active_cancellation_stops_the_read_and_queued_reads_remain_correlated() {
    run(async {
        let (mut write, input) = tokio::io::duplex(65536);
        let (output, mut read) = tokio::io::duplex(65536);
        let started = Arc::new(tokio::sync::Notify::new());
        let observe = started.clone();
        let server = tokio::spawn(mcp::serve(input, output, move |url| {
            let started = started.clone();
            async move {
                if url.ends_with("/slow") {
                    started.notify_one();
                    std::future::pending::<()>().await;
                }
                Ok("{\"text\":\"fixture\"}".to_owned())
            }
        }));
        let call = |id, url| {
            frame(
                Some(id),
                "tools/call",
                json!({"name":"read_web_page","arguments":{"url":url}}),
            )
        };
        write
            .write_all(
                frame(
                    Some(0),
                    "initialize",
                    json!({"protocolVersion":"2025-11-25"}),
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        write
            .write_all(call(1, "https://example.org/slow").as_bytes())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), observe.notified())
            .await
            .unwrap();
        write
            .write_all(call(2, "https://example.org/fast").as_bytes())
            .await
            .unwrap();
        write
            .write_all(frame(None, "notifications/cancelled", json!({"requestId":1})).as_bytes())
            .await
            .unwrap();
        write.shutdown().await.unwrap();
        let mut responses = String::new();
        read.read_to_string(&mut responses).await.unwrap();
        server.await.unwrap().unwrap();
        let rows: Vec<Value> = responses
            .lines()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], 0);
        assert_eq!(rows[1]["id"], 2);
        assert_eq!(
            rows[1]["result"]["content"][0]["text"],
            "{\"text\":\"fixture\"}"
        );
    });
}

#[test]
fn duplicate_and_ninth_pipelined_request_close_without_unbound_publication() {
    run(async {
        let hello = frame(
            Some(0),
            "initialize",
            json!({"protocolVersion":"2025-11-25"}),
        );
        let ping = frame(Some(1), "ping", json!({}));
        for payload in [
            format!("{hello}{ping}{ping}"),
            hello
                + (1..=8)
                    .map(|n| frame(Some(n), "ping", json!({})))
                    .collect::<String>()
                    .as_str(),
        ] {
            let (mut sender, input) = tokio::io::duplex(4096);
            let (out, mut receiver) = tokio::io::duplex(4096);
            sender.write_all(payload.as_bytes()).await.unwrap();
            sender.shutdown().await.unwrap();
            mcp::serve(input, out, |_| {
                std::future::ready(Err("PUBLIC_WEB_UNAVAILABLE"))
            })
            .await
            .unwrap();
            let mut output = String::new();
            receiver.read_to_string(&mut output).await.unwrap();
            assert!(output.is_empty());
        }
    })
}

#[test]
fn http_extraction_ignores_closing_tag_prefixes_and_unclosed_script() {
    run(async {
        for (body, expected_title, expected_text) in [
            ("<title>Real</titlecase> Name</TITLE><script>hidden</scripture>still hidden</SCRIPT ><p>Visible</p>", Some("Real Name"), "Visible"),
            ("<title>Unclosed</titlecase><script>secret</scripture>not visible", None, ""),
        ] {
            let page = http::read_with("https://example.org/".into(), move |url| async move {
                let (wire, mut peer) = tokio::io::duplex(65536);
                let exchange = tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut byte = [0u8; 1];
                    while !request.ends_with(b"\r\n\r\n") { peer.read_exact(&mut byte).await.unwrap(); request.push(byte[0]); }
                    peer.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).await.unwrap();
                    peer.write_all(body.as_bytes()).await.unwrap();
                });
                let result = http::transact(&url, wire).await;
                exchange.await.unwrap();
                result
            }).await.unwrap();
            let page: Value = serde_json::from_str(&page).unwrap();
            assert_eq!(page["title"].as_str(), expected_title);
            assert_eq!(page["text"], expected_text);
        }
    });
}
