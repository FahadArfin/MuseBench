//! Original account.mjs sequence on the fixed owned MSP transport. Account
//! labels, credentials, raw RPC errors and session authorities never escape.
use super::*;
use musebench_core::msp_handshake::Handshake;
#[cfg(test)]
use musebench_core::msp_handshake::FINGERPRINT;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeAccountState {
    AccountLogin, ApiKey, EnvironmentApiKey, EnvApiKey,
    Unauthenticated, NotLoggedIn, None, Unknown,
}
impl NativeAccountState {
    // 1.5.5-R11585.1 embedded experimental MSP AccountState/AccountStateKind.
    // The credential projection is the sole proof. Ignore labels and avatars.
    fn projected(version: &str, account: &Value) -> Result<Self, ProcessError> {
        if version != musebench_core::msp_handshake::SAVED_CHAT_VERSION {
            return Ok(Self::read(&account["state"]));
        }
        let required = account["credentialRequired"].as_bool().ok_or(ProcessError::Rejected)?;
        let state = account["state"].as_str().ok_or(ProcessError::Rejected)?;
        Ok(match (state, required) {
            ("accountLogin", true) => Self::AccountLogin,
            ("apiKey", _) => Self::ApiKey,
            ("envKey", _) => Self::EnvironmentApiKey,
            ("loggedOut", true) => Self::NotLoggedIn,
            _ => Self::Unknown,
        })
    }

    fn read(value: &Value) -> Self {
        match value.as_str() {
            Some("accountLogin") => Self::AccountLogin,
            Some("apiKey") => Self::ApiKey,
            Some("environmentApiKey") => Self::EnvironmentApiKey,
            Some("envApiKey") => Self::EnvApiKey,
            Some("unauthenticated") => Self::Unauthenticated,
            Some("notLoggedIn") => Self::NotLoggedIn,
            Some("none") => Self::None,
            _ => Self::Unknown,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceWindow {
    pub label: &'static str,
    pub remaining_percent: f64,
    pub resets_at_ms: Option<i64>,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeAllowance {
    pub windows: Vec<AllowanceWindow>,
    pub tier: Option<String>,
    pub observed_at_ms: Option<i64>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct NativeAccountReceipt {
    pub state: NativeAccountState,
    pub usage: NativeAllowance,
    pub usage_unavailable: bool,
    pub host_version: &'static str,
    pub schema_fingerprint: &'static str,
}

// This independent finite allowlist guards the actual OS pipe, even if a future
// exchange caller changes. There is no account login, session or execution arm.
pub(super) fn outbound(stage: u8) -> Result<Value, ProcessError> {
    Ok(match stage {
        0 => json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"musebench_billing","version":"0.1.0"},"capabilities":{"experimentalApi":true,"userInputDialogs":false}}}),
        3 => json!({"jsonrpc":"2.0","id":2,"method":"account/read","params":{}}),
        5 => json!({"jsonrpc":"2.0","id":3,"method":"usage/refresh","params":{}}),
        7 => json!({"jsonrpc":"2.0","id":4,"method":"usage/read","params":{}}),
        _ => return Err(ProcessError::Rejected),
    })
}
fn send(io: &mut CatalogIo<'_>, value: Value) -> Result<(), ProcessError> {
    io.send_line(&serde_json::to_vec(&value).map_err(|_| ProcessError::Rejected)?)
}
fn reply(io: &mut CatalogIo<'_>, id: u64) -> Result<Result<Value, ()>, ProcessError> {
    loop {
        let line = io.receive_line()?;
        let value: Value = serde_json::from_slice(&line).map_err(|_| ProcessError::Rejected)?;
        let object = value.as_object().ok_or(ProcessError::Rejected)?;
        if value["jsonrpc"] != "2.0" { return Err(ProcessError::Rejected); }
        if object.contains_key("method") {
            // SDK notifications are ignored, but server requests cannot request
            // credentials, tool execution or approval through this reader.
            if object.contains_key("id") || !value["method"].is_string() {
                return Err(ProcessError::Rejected);
            }
            continue;
        }
        if value["id"].as_u64() != Some(id)
            || object.contains_key("result") == object.contains_key("error")
            || object.keys().any(|key| !matches!(key.as_str(), "jsonrpc" | "id" | "result" | "error")) {
            return Err(ProcessError::Rejected);
        }
        if object.contains_key("error") {
            if !value["error"].is_object() { return Err(ProcessError::Rejected); }
            return Ok(Err(()));
        }
        return Ok(Ok(value["result"].clone()));
    }
}
fn exchange(io: &mut CatalogIo<'_>, refresh: bool) -> Result<(Handshake, NativeAccountReceipt), ProcessError> {
    let mut peer = io.handshake()?;
    let host_version = peer.host_version();
    let schema_fingerprint = peer.schema_fingerprint();
    let frame = peer.initialize("musebench_billing", "0.1.0").map_err(|_| ProcessError::Rejected)?;
    io.send_line(frame.strip_suffix(b"\n").ok_or(ProcessError::Rejected)?)?;
    loop {
        let mut line = io.receive_line()?; line.push(b'\n');
        if let Some(initialized) = peer.receive(&line).map_err(|_| ProcessError::Rejected)? {
            io.send_line(initialized.strip_suffix(b"\n").ok_or(ProcessError::Rejected)?)?;
            break;
        }
    }
    send(io, outbound(3)?)?;
    let account = reply(io, 2)?.map_err(|_| ProcessError::Rejected)?;
    let state = NativeAccountState::projected(host_version, &account)?;
    let mut usage = NativeAllowance::default();
    let mut usage_unavailable = false;
    if refresh && state == NativeAccountState::AccountLogin {
        send(io, outbound(5)?)?;
        match reply(io, 3)? {
            Err(()) => usage_unavailable = true,
            Ok(value) => {
                usage = normalize_allowance(&value);
                if usage.windows.is_empty() {
                    send(io, outbound(7)?)?;
                    match reply(io, 4)? {
                        Ok(value) => usage = normalize_allowance(&value),
                        Err(()) => usage_unavailable = true,
                    }
                }
                // On the 1.5.5 wire usage.tier is an internal ID. Only the
                // explicit refresh response carries a customer-facing name.
                if host_version == musebench_core::msp_handshake::SAVED_CHAT_VERSION {
                    usage.tier = value["tierName"].as_str()
                        .filter(|v| !v.trim().is_empty() && v.encode_utf16().count() <= 80
                            && !v.chars().any(char::is_control))
                        .map(str::to_owned);
                }
            }
        }
    }
    peer.begin_close().map_err(|_| ProcessError::Rejected)?;
    io.close_input();
    Ok((peer, NativeAccountReceipt { state, usage, usage_unavailable, host_version, schema_fingerprint }))
}
pub(in crate::process) fn read_account(
    image: &VerifiedMuseExecutable, selection: &str, profile: &CliEnvironment,
    refresh: bool, deadline: Instant, current: impl Fn() -> bool,
) -> Result<NativeAccountReceipt, ProcessError> {
    let app = image.checked_settings_account_path(selection).map_err(|_| ProcessError::Rejected)?;
    let valid = || image.is_current_for(selection) && current();
    let deadline = deadline.min(Instant::now() + Duration::from_secs(12));
    let ((mut peer, receipt), _) = run_probe(image, app, profile, profile.home(), deadline, &valid, Probe::Account, |io| exchange(io, refresh))?;
    // No allowance is published until actual EOF, zero root exit and an empty
    // owned Job have been observed by run_probe, within a separate 4s close bound.
    peer.eof().and_then(|()| peer.finish(true)).map_err(|_| ProcessError::Rejected)?;
    if !valid() { return Err(ProcessError::Disconnected); }
    Ok(receipt)
}

fn number(value: &Value) -> Option<f64> { value.as_f64().filter(|v| v.is_finite() && *v >= 0.) }
fn nullish<'a>(first: &'a Value, second: &'a Value) -> &'a Value { if first.is_null() {second} else {first} }
fn time_clip(value: f64, positive: bool) -> Option<i64> {
    (value.is_finite() && value < 8_640_000_000_000_000. && if positive { value > 0. } else { value >= 0. }).then_some(value.trunc() as i64)
}
fn normalize_allowance(value: &Value) -> NativeAllowance {
    let root = nullish(&value["subs_usage"], nullish(&value["usage"], value));
    let mut usage = NativeAllowance::default();
    for (key,label) in [("window","Current window"),("weekly","Weekly")] {
        let window = &root[key];
        let Some(used) = number(nullish(&window["usedPercent"], &window["used_percent"])) else { continue; };
        let reset = if !window["resetsAtMs"].is_null() { window["resetsAtMs"].as_f64() }
            else if let Some(seconds) = window["resets_at"].as_f64() { Some(seconds * 1000.) }
            else { window["resets_at"].as_str().and_then(iso_millis).map(|n| n as f64) };
        usage.windows.push(AllowanceWindow { label, remaining_percent: (100. - used).max(0.), resets_at_ms: reset.and_then(|n| time_clip(n,true)) });
    }
    usage.tier = root["tier"].as_str().map(|tier| {
        let mut count=0; tier.chars().filter(|c| *c > '\u{1f}').take_while(|c| {count+=c.len_utf16();count<=80}).collect()
    });
    usage.observed_at_ms = number(&root["observedAtMs"]).and_then(|n|time_clip(n,false));
    usage
}
// Explicit ISO dates/offsets used by MSP, and numeric epochs above. Ambiguous
// locale date strings are deliberately omitted rather than inventing a zone.
fn iso_millis(value: &str) -> Option<i64> {
    let bytes=value.as_bytes(); if !value.is_ascii() || bytes.len()<10 {return None;}
    let parse=|s:&str|if !s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit()){s.parse::<i64>().ok()}else{None};
    if bytes[4]!=b'-'||bytes[7]!=b'-'{return None;}
    let year=parse(&value[..4])?;let month=parse(&value[5..7])?;let day=parse(&value[8..10])?;
    if !(1..=12).contains(&month){return None;}
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month { 2 if leap => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31 };
    if !(1..=max_day).contains(&day){return None;}
    let adjusted=year-i64::from(month<=2);let era=adjusted.div_euclid(400);let yoe=adjusted-era*400;
    let doy=(153*(month+if month>2{-3}else{9})+2)/5+day-1;
    let days=era*146097+yoe*365+yoe/4-yoe/100+doy-719468;
    if value.len()==10{return days.checked_mul(86_400_000);}
    if bytes.len()<20||!matches!(bytes[10],b'T'|b't')||bytes[13]!=b':'||bytes[16]!=b':'{return None;}
    let hour=parse(&value[11..13])?;let minute=parse(&value[14..16])?;let second=parse(&value[17..19])?;
    if hour>24||minute>59||second>59{return None;}
    let mut at=19;let mut millis=0;
    if bytes.get(at)==Some(&b'.'){at+=1;let start=at;while bytes.get(at).is_some_and(u8::is_ascii_digit){at+=1;}if at==start{return None;}let fraction=&value[start..at];for i in 0..3{millis=millis*10+fraction.as_bytes().get(i).map_or(0,|v|(v-b'0')as i64);}}
    if hour==24&&(minute!=0||second!=0||millis!=0 || value[19..at].bytes().any(|b|b.is_ascii_digit() && b!=b'0')){return None;}
    let offset=match bytes.get(at){Some(b'Z'|b'z') if at+1==bytes.len()=>0,Some(b'+'|b'-') if at+6==bytes.len()&&bytes[at+3]==b':'=>{let h=parse(&value[at+1..at+3])?;let m=parse(&value[at+4..at+6])?;if h>23||m>59{return None;}(h*60+m)*60_000*if bytes[at]==b'+'{1}else{-1}},_=>return None};
    days.checked_mul(86_400_000)?.checked_add(hour*3_600_000+minute*60_000+second*1000+millis-offset)
}

#[cfg(test)]
#[path="sessionless_account_test.rs"]
mod tests;

#[cfg(test)]
mod date_boundary_tests {
    use super::iso_millis;
    #[test]
    fn rejects_impossible_dates_and_nonzero_end_of_day_fraction() {
        for invalid in ["2023-02-29", "2024-04-31", "1900-02-29", "2024-01-01T24:00:00.0001Z"] {
            assert!(iso_millis(invalid).is_none(), "{invalid}");
        }
        assert!(iso_millis("2024-02-29").is_some());
        assert!(iso_millis("2000-02-29").is_some());
        assert!(iso_millis("2024-01-01T24:00:00.0000Z").is_some());
    }
}

pub(super) fn verify_account(image:&VerifiedMuseExecutable,app:&Path,profile:&CliEnvironment,deadline:Instant,current:&dyn Fn()->bool)->Result<(),ProcessError>{
    let ((mut peer,receipt),_)=run_probe(image,app,profile,profile.home(),deadline.min(Instant::now()+Duration::from_secs(12)),current,Probe::Account,|io|exchange(io,false))?;
    peer.eof().and_then(|()|peer.finish(true)).map_err(|_|ProcessError::Rejected)?;
    if receipt.state!=NativeAccountState::AccountLogin||!current(){return Err(ProcessError::Rejected);}Ok(())
}
