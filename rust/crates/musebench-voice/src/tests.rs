use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
    response::Response,
};
use serde_json::{json, Value};
use tower::ServiceExt;
fn fixture() -> AppState {
    AppState::new(
        Connection::open_in_memory().unwrap(),
        Config {
            origin: "https://voice.example.com".into(),
            app_id: "123".into(),
            secret: "private".into(),
            user_seconds: 1200,
            total_seconds: 1800,
        },
        "fixture".into(),
    )
}
async fn post(s: &AppState, path: &str, body: Value, headers: &HeaderMap) -> Response {
    let mut r = Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    r.headers_mut().extend(headers.clone());
    app(s.clone()).oneshot(r).await.unwrap()
}
async fn json_body(r: Response) -> Value {
    serde_json::from_slice(&to_bytes(r.into_body(), 8192).await.unwrap()).unwrap()
}
async fn login(s: &AppState, owner: &str) -> HeaderMap {
    let headers = HeaderMap::new();
    let pair = json_body(post(s, "/auth/device", json!({}), &headers).await).await;
    let poll = json!({"device_code":pair["device_code"]});
    assert_eq!(
        post(s, "/auth/token", poll.clone(), &headers)
            .await
            .status(),
        202
    );
    let page = app(s.clone())
        .oneshot(
            Request::get(format!(
                "/auth/activate?code={}",
                pair["user_code"].as_str().unwrap()
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page.headers()["cache-control"], "no-store");
    let cookie = page.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = String::from_utf8(to_bytes(page.into_body(), 8192).await.unwrap().to_vec()).unwrap();
    assert!(!html.contains("private") && !html.contains(pair["device_code"].as_str().unwrap()));
    let state = html
        .split("&amp;state=")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(auth::consume(s, state, &headers).await.is_err());
    let mut bound = HeaderMap::new();
    bound.insert("cookie", cookie.parse().unwrap());
    let device = auth::consume(s, state, &bound).await.unwrap();
    assert!(auth::consume(s, state, &bound).await.is_err());
    // Only Facebook's server-to-server identity response is substituted.
    auth::approve(s, device, owner.to_string()).await.unwrap();
    let token = json_body(post(s, "/auth/token", poll.clone(), &headers).await).await;
    assert_eq!(post(s, "/auth/token", poll, &headers).await.status(), 401);
    let mut h = HeaderMap::new();
    h.insert(
        "authorization",
        format!("Bearer {}", token["access_token"].as_str().unwrap())
            .parse()
            .unwrap(),
    );
    h
}
#[tokio::test]
async fn pairing_logout_and_expiration() {
    let s = fixture();
    let h = login(&s, "alice").await;
    let live = s.reserve(&h, 600).await.unwrap();
    assert!(live.valid().await);
    assert_eq!(post(&s, "/auth/logout", json!({}), &h).await.status(), 204);
    assert!(!live.valid().await);
    assert_eq!(s.reserve(&h, 1).await.err(), Some(DENIED));
    let h = login(&s, "bob").await;
    s.db.lock()
        .unwrap()
        .execute("UPDATE sessions SET expires=0", [])
        .unwrap();
    assert_eq!(s.reserve(&h, 1).await.err(), Some(DENIED));
}
#[tokio::test]
async fn limits_survive_new_sessions_and_concurrent_use() {
    let s = fixture();
    let a = login(&s, "alice").await;
    let other = login(&s, "alice").await;
    let b = login(&s, "bob").await;
    let (x, y) = tokio::join!(s.reserve(&a, 700), s.reserve(&other, 700));
    assert_eq!(x.is_ok() as u8 + y.is_ok() as u8, 1);
    let mut lease = x.or(y).unwrap();
    assert!(!lease.charge(701).await);
    assert!(lease.charge(600).await);
    let _second = s.reserve(&a, 600).await.unwrap();
    assert_eq!(s.reserve(&other, 1).await.err(), Some(LIMIT));
    assert_eq!(s.reserve(&b, 601).await.err(), Some(LIMIT));
    let _third = s.reserve(&b, 600).await.unwrap();
}
#[tokio::test]
async fn no_code_or_chat_proxy() {
    let s = fixture();
    let h = login(&s, "a").await;
    assert_eq!(
        post(&s, "/v1/chat/completions", json!({}), &h)
            .await
            .status(),
        404
    );
    assert_eq!(s.reserve(&HeaderMap::new(), 1).await.err(), Some(DENIED));
    let mut wrong = HeaderMap::new();
    wrong.insert("authorization", "Bearer LLM_fixture".parse().unwrap());
    assert_eq!(s.reserve(&wrong, 1).await.err(), Some(DENIED));
}

#[path = "live.rs"]
mod live;

#[tokio::test]
async fn denied_login_never_issues_a_session() {
    let s = fixture();
    let pair = json_body(post(&s, "/auth/device", json!({}), &HeaderMap::new()).await).await;
    let page = app(s.clone())
        .oneshot(
            Request::get(format!(
                "/auth/activate?code={}",
                pair["user_code"].as_str().unwrap()
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    let cookie = page.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = String::from_utf8(to_bytes(page.into_body(), 8192).await.unwrap().to_vec()).unwrap();
    let state = html
        .split("&amp;state=")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let res = app(s.clone())
        .oneshot(
            Request::get(format!("/auth/facebook?state={state}&error=access_denied"))
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
    assert!(res.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    let poll = json!({"device_code":pair["device_code"]});
    assert_eq!(
        post(&s, "/auth/token", poll.clone(), &HeaderMap::new())
            .await
            .status(),
        202
    );
    s.db.lock()
        .unwrap()
        .execute("UPDATE devices SET expires=0", [])
        .unwrap();
    assert_eq!(
        post(&s, "/auth/token", poll, &HeaderMap::new())
            .await
            .status(),
        401
    );
}
