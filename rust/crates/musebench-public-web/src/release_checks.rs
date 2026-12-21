use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn fixed_release_request_validates_original_listing_and_refuses_redirects() {
    let original = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-original-release-check.mjs").output().unwrap();
    assert!(original.status.success(), "{}", String::from_utf8_lossy(&original.stderr));
    let fixture: Value = serde_json::from_slice(&original.stdout).unwrap();
    let listing = fixture["listing"].to_string();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let url = Url::parse("https://api.github.com/repos/FahadArfin/MuseBench/releases/latest").unwrap();
        let send = |header: String, listing: bool| {
            let url = url.clone();
            async move {
                let (client, mut peer) = tokio::io::duplex(32_768);
                let writer = tokio::spawn(async move {
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        let mut byte=[0];peer.read_exact(&mut byte).await.unwrap();request.push(byte[0]);assert!(request.len() < 4096);
                    }
                    let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
                    assert!(request.starts_with("get /repos/fahadarfin/musebench/releases/latest http/1.1\r\n"));
                    assert!(request.contains("host: api.github.com"));assert!(!request.contains("authorization"));assert!(!request.contains("cookie"));
                    peer.write_all(header.as_bytes()).await.unwrap();
                });
                let received = exchange(client,&url,listing,MAX_LIST).await;
                writer.await.unwrap();received
            }
        };
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",listing.len(),listing);
        let Ok(Body::Data(bytes)) = send(reply, true).await else { panic!("official fixture was rejected") };
        let verified = parse_listing(&bytes).unwrap();
        assert_eq!(verified.notes,fixture["releaseNotes"].as_str().unwrap());
        assert_eq!(verified.published_at.as_deref(),fixture["releaseDate"].as_str());
        assert_eq!(notes::plain(&"😃".repeat(9_000)).encode_utf16().count(),8_000);
        assert!(notes::published_date("no date").is_none());
        assert_eq!(verified.version,"1.2.3"); assert_eq!(verified.assets.len(),3);
        let mut wrong=fixture["listing"].clone();
        wrong["assets"][0]["browser_download_url"]=serde_json::json!("https://github.com/another-owner/installer.exe");
        assert!(parse_listing(&serde_json::to_vec(&wrong).unwrap()).is_err());
        let wrong_redirect="HTTP/1.1 302 Found\r\nLocation: https://example.org/installer\r\nContent-Length: 0\r\n\r\n".to_owned();
        assert!(matches!(send(wrong_redirect,false).await,Err(Invalid)));
        let limited="HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n".to_owned();
        assert!(matches!(send(limited,true).await,Err(RateLimited)));
    });
}
