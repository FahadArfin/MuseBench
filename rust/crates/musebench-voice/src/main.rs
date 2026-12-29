//! Single-instance voice service. The desktop never receives the provider key.
mod auth;
mod relay;
mod store;
use axum::{
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Router,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    env,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::Lease;

type Result<T, E = StatusCode> = std::result::Result<T, E>;
const FAILED: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const DENIED: StatusCode = StatusCode::UNAUTHORIZED;
const LIMIT: StatusCode = StatusCode::TOO_MANY_REQUESTS;
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s))
}
fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| FAILED)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
fn bearer(h: &HeaderMap) -> Result<String> {
    let t = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(DENIED)?;
    if t.len() != 68 || !t.starts_with("mbv_") || !t[4..].bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    Ok(hash(t))
}

struct Config {
    origin: String,
    app_id: String,
    secret: String,
    user_seconds: u32,
    total_seconds: u32,
}
#[derive(Clone)]
struct AppState {
    config: Arc<Config>,
    provider_key: Arc<str>,
    http: reqwest::Client,
    db: Arc<Mutex<Connection>>,
}
impl AppState {
    fn new(db: Connection, config: Config, key: String) -> Self {
        db.execute_batch(include_str!("schema.sql"))
            .expect("voice database initialization");
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(60))
            .build()
            .expect("HTTPS");
        Self {
            config: Arc::new(config),
            provider_key: key.into(),
            http,
            db: Arc::new(Mutex::new(db)),
        }
    }
}
fn app(state: AppState) -> Router {
    Router::new().route("/health",get(||async{StatusCode::NO_CONTENT}))
 .route("/auth/device",post(auth::device)).route("/auth/activate",get(auth::activate))
 .route("/auth/facebook",get(auth::callback)).route("/auth/token",post(auth::token))
 .route("/auth/logout",post(auth::logout))
 .layer(axum::extract::DefaultBodyLimit::max(1024))
 .merge(relay::routes())
 .layer(axum::middleware::map_response(|mut r:axum::response::Response|async move{
 for (name,value) in [("cache-control","no-store"),("referrer-policy","no-referrer"),("x-content-type-options","nosniff"),("content-security-policy","default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")] {
 r.headers_mut().insert(name,axum::http::HeaderValue::from_static(value));
 }r
 })).with_state(state)
}
fn required(name: &str) -> String {
    env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty() && s.trim() == s)
        .unwrap_or_else(|| panic!("Configure {name}"))
}
#[tokio::main]
async fn main() {
    let origin = required("MUSEBENCH_VOICE_ORIGIN");
    let url = url::Url::parse(&origin).expect("invalid public origin");
    assert!(
        url.scheme() == "https"
            && url.domain().is_some()
            && url.origin().ascii_serialization() == origin
            && url.port().is_none(),
        "Expected https://hostname"
    );
    let user_seconds = required("VOICE_USER_DAILY_SECONDS")
        .parse::<u32>()
        .expect("user quota");
    let total_seconds = required("VOICE_TOTAL_DAILY_SECONDS")
        .parse::<u32>()
        .expect("global quota");
    assert!(user_seconds >= 1200 && total_seconds >= user_seconds);
    let config = Config {
        origin,
        app_id: required("VOICE_FACEBOOK_APP_ID"),
        secret: required("VOICE_FACEBOOK_APP_SECRET"),
        user_seconds,
        total_seconds,
    };
    let key = required("VOICE_META_API_KEY");
    assert!(
        key.starts_with("LLM_") && !key.contains(char::is_whitespace),
        "Invalid voice provider key"
    );
    let state = AppState::new(
        Connection::open(required("VOICE_DATABASE")).expect("voice database"),
        config,
        key,
    );
    let port = env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse::<u16>()
        .expect("port");
    let socket = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .expect("loopback bind");
    axum::serve(socket, app(state)).await.expect("serve")
}
#[cfg(test)]
mod tests;
