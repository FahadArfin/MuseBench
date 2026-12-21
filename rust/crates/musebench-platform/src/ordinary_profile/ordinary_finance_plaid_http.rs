use super::plaid_runtime::{PlaidEndpoint, PlaidError};
use serde_json::{json, Value};
use std::{
    ffi::c_void,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const MAX_REQUEST: usize = 2 * 1024 * 1024;
const VERSION: &str = "2020-09-14";

fn wipe(value: &mut Value) {
    match value {
        Value::String(v) => v.zeroize(),
        Value::Array(v) => v.iter_mut().for_each(wipe),
        Value::Object(v) => v.values_mut().for_each(wipe),
        _ => (),
    }
}
fn payload(client_id: &str, secret: &str, p: Value) -> Result<Zeroizing<Vec<u8>>, PlaidError> {
    if client_id.is_empty()
        || secret.is_empty()
        || client_id.encode_utf16().count() > 200
        || secret.encode_utf16().count() > 200
        || client_id.chars().any(char::is_control)
        || secret.chars().any(char::is_control)
    {
        return Err(PlaidError::local("Invalid Plaid configuration."));
    }
    let mut p = p;
    let obj = p
        .as_object_mut()
        .ok_or_else(|| PlaidError::local("Invalid Plaid request."))?;
    obj.insert("client_id".into(), json!(client_id));
    obj.insert("secret".into(), json!(secret));
    let bytes = serde_json::to_vec(&p).map_err(|_| PlaidError::local("Invalid Plaid request."));
    wipe(&mut p);
    let bytes = Zeroizing::new(bytes?);
    if bytes.len() > MAX_REQUEST {
        return Err(PlaidError::local(
            "Plaid request exceeds the supported size.",
        ));
    }
    Ok(bytes)
}
fn response(status: u32, bytes: &[u8]) -> Result<Value, PlaidError> {
    let parsed: Value = serde_json::from_slice(bytes).map_err(|_| PlaidError::uncertain())?;
    if (300..400).contains(&status) || status >= 500 || status < 200 {
        return Err(PlaidError::uncertain());
    }
    let code = parsed
        .get("error_code")
        .and_then(Value::as_str)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 100
                && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        });
    if let Some(code) = code {
        return Err(PlaidError::provider(code));
    }
    if parsed
        .get("error_code")
        .is_some_and(|v| !v.is_null() && v != false && v != "")
    {
        return Err(PlaidError::provider("PLAID_REQUEST_FAILED"));
    }
    if !(200..300).contains(&status) {
        // Redirects and server failures can follow a committed mutation.
        return Err(if (400..500).contains(&status) {
            PlaidError::provider("PLAID_REQUEST_FAILED")
        } else {
            PlaidError::uncertain()
        });
    }
    if !parsed.is_object() {
        return Err(PlaidError::uncertain());
    }
    Ok(parsed)
}
fn append_response(output: &mut Vec<u8>, chunk: &[u8]) -> Result<(), PlaidError> {
    if output.len().checked_add(chunk.len()).is_none_or(|n| n > MAX_RESPONSE) {
        return Err(PlaidError::response_limit());
    }
    output.extend_from_slice(chunk);
    Ok(())
}

fn remaining(deadline: Instant) -> Result<i32, PlaidError> {
    let duration = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(30));
    if duration.is_zero() {
        return Err(PlaidError::uncertain());
    }
    Ok(duration.as_millis().max(1).min(i32::MAX as u128) as i32)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpConnect(
        session: *mut c_void,
        server: *const u16,
        port: u16,
        reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        connect: *mut c_void,
        verb: *const u16,
        path: *const u16,
        version: *const u16,
        referer: *const u16,
        accept: *const *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetOption(handle: *mut c_void, option: u32, buffer: *mut c_void, length: u32) -> i32;
    fn WinHttpSetTimeouts(
        handle: *mut c_void,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: *mut c_void,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        request: *mut c_void,
        level: u32,
        name: *const u16,
        buffer: *mut c_void,
        length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(
        request: *mut c_void,
        buffer: *mut c_void,
        bytes: u32,
        read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}
struct Handle(*mut c_void);
impl Handle {
    fn new(value: *mut c_void) -> Result<Self, PlaidError> {
        if value.is_null() {
            Err(PlaidError::local("Plaid connection is unavailable."))
        } else {
            Ok(Self(value))
        }
    }
    fn timeouts(&self, deadline: Instant) -> Result<(), PlaidError> {
        let n = remaining(deadline)?;
        if unsafe { WinHttpSetTimeouts(self.0, n, n, n, n) } == 0 {
            return Err(PlaidError::uncertain());
        }
        Ok(())
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

// Fixed Plaid HTTPS origins only. WinHTTP performs its normal certificate and
// hostname verification; no certificate exceptions, custom proxies, redirect
// handlers or caller-supplied origins are installed.
pub(super) fn call(
    environment: &str,
    client_id: &str,
    secret: &str,
    endpoint: PlaidEndpoint,
    p: Value,
    deadline: Instant,
) -> Result<Value, PlaidError> {
    let origin = match environment {
        "sandbox" => Origin::Sandbox,
        "production" => Origin::Production,
        _ => return Err(PlaidError::local("Invalid Plaid environment.")),
    };
    request(origin, client_id, secret, endpoint, p, deadline)
}
enum Origin {
    Sandbox,
    Production,
    #[cfg(test)]
    Loopback(u16),
}
fn request(
    origin: Origin,
    client_id: &str,
    secret: &str,
    endpoint: PlaidEndpoint,
    p: Value,
    deadline: Instant,
) -> Result<Value, PlaidError> {
    let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
    let (host, port, flags) = match origin {
        Origin::Sandbox => ("sandbox.plaid.com", 443, 0x0080_0000),
        Origin::Production => ("production.plaid.com", 443, 0x0080_0000),
        #[cfg(test)]
        Origin::Loopback(port) => ("127.0.0.1", port, 0),
    };
    if Instant::now() >= deadline {
        return Err(PlaidError::local("Plaid request timed out."));
    }
    let body = payload(client_id, secret, p)?;
    let session = Handle::new(unsafe {
        WinHttpOpen(
            wide("MuseBench").as_ptr(),
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    })?;
    session.timeouts(deadline)?;
    let connection =
        Handle::new(unsafe { WinHttpConnect(session.0, wide(host).as_ptr(), port, 0) })?;
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            wide("POST").as_ptr(),
            wide(endpoint.path()).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    })?;
    // Only the explicit JSON application credentials are sent. Disable Windows
    // automatic authentication, redirects and session-managed cookies.
    let mut disabled: u32 = 1 | 2 | 4;
    if unsafe { WinHttpSetOption(request.0, 63, (&mut disabled as *mut u32).cast(), 4) } == 0 {
        return Err(PlaidError::local(
            "Plaid request restrictions are unavailable.",
        ));
    }
    // WINHTTP_OPTION_REDIRECT_POLICY / WINHTTP_OPTION_REDIRECT_POLICY_NEVER.
    let mut redirect: u32 = 0;
    if unsafe { WinHttpSetOption(request.0, 88, (&mut redirect as *mut u32).cast(), 4) } == 0 {
        return Err(PlaidError::local(
            "Plaid redirect protection is unavailable.",
        ));
    }
    request.timeouts(deadline)?;
    let headers = wide(&format!(
        "Content-Type: application/json\r\nPlaid-Version: {VERSION}\r\n"
    ));
    let len = u32::try_from(body.len())
        .map_err(|_| PlaidError::local("Plaid request exceeds the supported size."))?;
    // From this point, a failed transport may have reached the provider.
    if unsafe {
        WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            u32::MAX,
            body.as_ptr().cast(),
            len,
            len,
            0,
        )
    } == 0
    {
        return Err(PlaidError::uncertain());
    }
    request.timeouts(deadline)?;
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(PlaidError::uncertain());
    }
    let mut status: u32 = 0;
    let mut size = 4u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            19 | 0x2000_0000,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            std::ptr::null_mut(),
        )
    } == 0
        || size != 4
    {
        return Err(PlaidError::uncertain());
    }
    let mut output = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new(vec![0u8; 16384]);
    loop {
        request.timeouts(deadline)?;
        let mut count = 0u32;
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut count,
            )
        } == 0
        {
            return Err(PlaidError::uncertain());
        }
        if count == 0 {
            break;
        }
        let bytes = chunk.get(..count as usize).ok_or_else(PlaidError::uncertain)?;
        append_response(&mut output, bytes)?;
    }
    if Instant::now() >= deadline {
        return Err(PlaidError::uncertain());
    }
    response(status, &output)
}

// The test-only literal loopback origin reuses the production WinHTTP request
// path, including option setup, framing, response bounds and authentication.
#[cfg(test)]
pub(super) fn call_loopback(
    port: u16,
    client_id: &str,
    secret: &str,
    endpoint: PlaidEndpoint,
    p: Value,
    deadline: Instant,
) -> Result<Value, PlaidError> {
    if port == 0 {
        return Err(PlaidError::invalid());
    }
    request(
        Origin::Loopback(port),
        client_id,
        secret,
        endpoint,
        p,
        deadline,
    )
}

#[cfg(test)]
mod response_limit_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn oversized_plaid_response_is_rejected_before_appending() {
        let mut output = vec![0; MAX_RESPONSE - 1];
        append_response(&mut output, &[1]).unwrap();
        assert_eq!(output.len(), MAX_RESPONSE);
        assert_eq!(append_response(&mut output, &[2]).unwrap_err().code, "RESPONSE_LIMIT");
        assert_eq!(output.len(), MAX_RESPONSE);
        assert_eq!(output.last(), Some(&1));
    }
}

#[cfg(test)]
mod oversized_transport_tests {
    use super::*;
    use std::{io::{Read, Write}, net::{Ipv4Addr, TcpListener}, thread};

    #[test]
    fn oversized_plaid_loopback_preserves_endpoint_outcome_classification() {
        for endpoint in [PlaidEndpoint::AccountsGet, PlaidEndpoint::Remove] {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let worker = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let end = loop {
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&buf[..n]);
                    if let Some(i) = request.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
                    assert!(request.len() < 32768);
                };
                let headers = std::str::from_utf8(&request[..end]).unwrap();
                let length: usize = headers.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                }).unwrap();
                while request.len() < end + length {
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&buf[..n]);
                }
                let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MAX_RESPONSE + 1);
                // The client can close as soon as its cap is reached.
                let _ = socket.write_all(header.as_bytes());
                let chunk = [b' '; 16384];
                for _ in 0..(MAX_RESPONSE / chunk.len()) {
                    if socket.write_all(&chunk).is_err() { return; }
                }
                let _ = socket.write_all(b" ");
            });
            let error = call_loopback(port, "synthetic-client", "synthetic-secret", endpoint,
                json!({}), Instant::now() + Duration::from_secs(30)).unwrap_err();
            worker.join().unwrap();
            let error = super::super::plaid_runtime::normalize_call_error(endpoint, error);
            if endpoint == PlaidEndpoint::AccountsGet {
                assert_eq!(error.code, "RESPONSE_LIMIT");
                assert!(!error.unknown());
            } else {
                assert!(error.unknown());
            }
        }
    }
}
