use super::*;
use axum::{
    extract::{Query, State},
    response::{Html, IntoResponse, Response},
    Json,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;
use store::unavailable;
const LIFETIME: i64 = 30 * 86400;
const COOKIE: &str = "__Host-mbv=";
const GRAPH: &str = "https://graph.facebook.com/v24.0";

pub async fn device(State(s): State<AppState>) -> Result<Response> {
    let device = random()?;
    let code = random()?[..8].to_ascii_uppercase();
    let d = hash(&device);
    let c = hash(&code);
    s.write(move |tx| {
        let t = now();
        tx.execute("DELETE FROM throttle WHERE bucket<?", [t / 60])
            .map_err(unavailable)?;
        let count: i64 = tx
            .query_row(
                "INSERT INTO throttle VALUES (?,1)
             ON CONFLICT(bucket) DO UPDATE SET count=count+1 RETURNING count",
                [t / 60],
                |r| r.get(0),
            )
            .map_err(unavailable)?;
        if count > 60 {
            return Err(LIMIT);
        }
        if count == 1 {
            for sql in [
                "DELETE FROM devices WHERE expires<=?",
                "DELETE FROM sessions WHERE expires<=?",
            ] {
                tx.execute(sql, [t]).map_err(unavailable)?;
            }
            tx.execute("DELETE FROM usage WHERE day<?", [t / 86400 - 1])
                .map_err(unavailable)?;
        }
        tx.execute(
            "INSERT INTO devices(device,code,expires) VALUES(?,?,?)",
            params![d, c, t + 300],
        )
        .map_err(unavailable)?;
        Ok(())
    })
    .await?;
    Ok(Json(json!({"device_code":device,"user_code":code})).into_response())
}
#[derive(Deserialize)]
pub struct Activation {
    code: String,
}
fn callback_url(s: &AppState) -> String {
    format!("{}/auth/facebook", s.config.origin)
}
pub async fn activate(State(s): State<AppState>, Query(a): Query<Activation>) -> Result<Response> {
    if a.code.len() != 8 || !a.code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    let state = random()?;
    let browser = random()?;
    let challenge = hash(&state);
    let binding = hash(&browser);
    let code = hash(&a.code);
    s.write(move |tx| {
        let n = tx
            .execute(
                "UPDATE devices SET state=?,browser=? WHERE code=? AND expires>? AND owner IS NULL",
                params![challenge, binding, code, now()],
            )
            .map_err(unavailable)?;
        if n != 1 {
            return Err(DENIED);
        }
        Ok(())
    })
    .await?;
    let mut url = url::Url::parse("https://www.facebook.com/v24.0/dialog/oauth").unwrap();
    url.query_pairs_mut()
        .append_pair("client_id", &s.config.app_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", &callback_url(&s))
        .append_pair("state", &state);
    let html = include_str!("activate.html")
        .replace("{{CODE}}", &a.code)
        .replace("{{LINK}}", &url.as_str().replace('&', "&amp;"));
    Ok((
        [(
            "set-cookie",
            format!("{COOKIE}{browser}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=300"),
        )],
        Html(html),
    )
        .into_response())
}
#[derive(Deserialize)]
pub struct Callback {
    state: String,
    code: Option<String>,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
}
#[derive(Deserialize)]
struct Identity {
    id: String,
}
async fn identity(s: &AppState, code: String) -> Result<String> {
    let token = s
        .http
        .post(format!("{GRAPH}/oauth/access_token"))
        .form(&[
            ("client_id", s.config.app_id.as_str()),
            ("client_secret", &s.config.secret),
            ("redirect_uri", &callback_url(s)),
            ("code", &code),
        ])
        .send()
        .await
        .map_err(|_| FAILED)?
        .error_for_status()
        .map_err(|_| DENIED)?
        .json::<Token>()
        .await
        .map_err(|_| DENIED)?;
    let user = s
        .http
        .get(format!("{GRAPH}/me?fields=id"))
        .bearer_auth(token.access_token)
        .send()
        .await
        .map_err(|_| FAILED)?
        .error_for_status()
        .map_err(|_| DENIED)?
        .json::<Identity>()
        .await
        .map_err(|_| DENIED)?;
    if user.id.is_empty() || !user.id.bytes().all(|c| c.is_ascii_digit()) {
        return Err(DENIED);
    }
    Ok(hash(&format!("{}:{}", s.config.app_id, user.id)))
}

pub(crate) async fn consume(s: &AppState, state: &str, headers: &HeaderMap) -> Result<String> {
    let browser = headers
        .get("cookie")
        .and_then(|x| x.to_str().ok())
        .and_then(|h| h.split(';').find_map(|c| c.trim().strip_prefix(COOKIE)))
        .ok_or(DENIED)?;
    let binding = hash(browser);
    let challenge = hash(state);
    s.write(move |tx| {
        tx.query_row(
            "UPDATE devices SET state=NULL,browser=NULL
             WHERE state=? AND browser=? AND owner IS NULL AND expires>? RETURNING device",
            params![challenge, binding, now()],
            |r| r.get(0),
        )
        .map_err(|_| DENIED)
    })
    .await
}
pub(crate) async fn approve(s: &AppState, device: String, owner: String) -> Result<()> {
    s.write(move |tx| {
        let n = tx.execute(
            "UPDATE devices SET owner=? WHERE device=? AND owner IS NULL AND state IS NULL AND expires>?",
            params![owner, device, now()],
        ).map_err(unavailable)?;
        if n != 1 { return Err(DENIED); }
        Ok(())
    }).await
}
pub async fn callback(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(c): Query<Callback>,
) -> Response {
    let paired = async {
        let device = consume(&s, &c.state, &headers).await?;
        let owner = identity(&s, c.code.ok_or(DENIED)?).await?;
        approve(&s, device, owner).await
    }
    .await;
    let (status, title, text) = match paired {
        Ok(()) => (
            StatusCode::OK,
            "Voice is ready",
            "Return to MuseBench. You can close this tab.",
        ),
        Err(status) => (
            status,
            "Voice isn’t connected",
            "Return to MuseBench and start sign-in again.",
        ),
    };
    let head = include_str!("activate.html")
        .split("<section>")
        .next()
        .unwrap();
    let html = Html(format!("{head}<h1>{title}</h1><p>{text}</p></main></html>"));
    let clear = [(
        "set-cookie",
        "__Host-mbv=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0",
    )];
    (status, clear, html).into_response()
}
#[derive(Deserialize)]
pub struct Poll {
    device_code: String,
}
pub async fn token(State(s): State<AppState>, Json(p): Json<Poll>) -> Result<Response> {
    let device = hash(&p.device_code);
    s.write(move |tx| {
        let owner: Option<String> = tx
            .query_row(
                "SELECT owner FROM devices WHERE device=? AND expires>?",
                params![device, now()],
                |r| r.get(0),
            )
            .map_err(|_| DENIED)?;
        let Some(owner) = owner else {
            return Ok(StatusCode::ACCEPTED.into_response());
        };
        let key = format!("mbv_{}", random()?);
        tx.execute("DELETE FROM devices WHERE device=?", [device])
            .map_err(unavailable)?;
        tx.execute(
            "INSERT INTO sessions VALUES(?,?,?)",
            params![hash(&key), owner, now() + LIFETIME],
        )
        .map_err(unavailable)?;
        Ok(Json(json!({"access_token":key,"expires_in":LIFETIME})).into_response())
    })
    .await
}
pub async fn logout(State(s): State<AppState>, headers: HeaderMap) -> Result<StatusCode> {
    let key = bearer(&headers)?;
    s.write(move |tx| {
        tx.execute("DELETE FROM sessions WHERE token=?", [key])
            .map_err(unavailable)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
