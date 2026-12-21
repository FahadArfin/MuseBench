//! One foreground OAuth attempt. Only an exact, authenticated response can
//! consume it. Invalid browser requests never disclose submitted parameters.
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const PATH: &str = "/oauth/mcp/callback";
const UNAVAILABLE: &str = "callback-unavailable";
const LIMIT: usize = 16_384;
const MAX_CLIENTS: usize = 8;
const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>Device sign-in</title><p>You can return to MuseBench.</p>"#;

pub(crate) struct Callback {
    listener: TcpListener,
    authority: String,
}
impl Callback {
    pub(crate) fn bind(port: u16) -> Result<Self, &'static str> {
        if port != 0 && port < 1024 {
            return Err(UNAVAILABLE);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|_| UNAVAILABLE)?;
        listener.set_nonblocking(true).map_err(|_| UNAVAILABLE)?;
        let address = listener.local_addr().map_err(|_| UNAVAILABLE)?;
        if address.ip() != Ipv4Addr::LOCALHOST || address.port() < 1024 {
            return Err(UNAVAILABLE);
        }
        Ok(Self {
            listener,
            authority: address.to_string(),
        })
    }

    pub(crate) fn uri(&self) -> String {
        format!("http://{}{PATH}", self.authority)
    }

    pub(crate) fn wait(
        self,
        state: &str,
        issuer: &str,
        require_issuer: bool,
        until: Instant,
        current: &dyn Fn() -> bool,
    ) -> Result<Zeroizing<String>, &'static str> {
        if state.len() != 43
            || !state
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || issuer.is_empty()
            || issuer.len() > 8192
            || issuer.bytes().any(|b| b.is_ascii_control())
        {
            return Err(UNAVAILABLE);
        }
        let until = until.min(Instant::now() + Duration::from_secs(600));
        let check = || {
            if Instant::now() >= until {
                Err("expired")
            } else if !current() {
                Err("cancelled")
            } else if Instant::now() >= until {
                Err("expired")
            } else {
                Ok(())
            }
        };
        let mut clients = Vec::<Client>::with_capacity(MAX_CLIENTS);
        loop {
            check()?;
            // Browsers can open idle speculative connections ahead of the
            // redirect. Do not wait on one such connection or spawn threads.
            for _ in clients.len()..MAX_CLIENTS {
                match self.listener.accept() {
                    Ok((socket, peer)) => {
                        if peer.ip() == Ipv4Addr::LOCALHOST && socket.set_nonblocking(true).is_ok()
                        {
                            clients.push(Client::new(socket));
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => return Err(UNAVAILABLE),
                }
            }
            let mut i = 0;
            while i < clients.len() {
                let next = clients[i].poll(&self.authority, state, issuer, require_issuer);
                let Some(result) = next else {
                    i += 1;
                    continue;
                };
                let mut client = clients.swap_remove(i);
                let receipt = match result {
                    Err(status) => {
                        client.reply(status);
                        continue;
                    }
                    Ok(receipt) => receipt,
                };
                if let Err(reason) = check() {
                    client.reply(409);
                    return Err(reason);
                }
                // This listener and every other connection retire with self,
                // even when the browser closes before reading the response.
                client.reply(200);
                check()?;
                return receipt.ok_or("access-denied");
            }
            std::thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(25)),
            );
        }
    }
}

type Receipt = Result<Option<Zeroizing<String>>, u16>;
struct Client {
    socket: TcpStream,
    expires: Instant,
    bytes: Zeroizing<Vec<u8>>,
    used: usize,
}
impl Client {
    fn new(socket: TcpStream) -> Self {
        Self {
            socket,
            expires: Instant::now() + Duration::from_secs(10),
            bytes: Zeroizing::new(vec![0; LIMIT * 2 + 32]),
            used: 0,
        }
    }
    fn poll(&mut self, host: &str, state: &str, issuer: &str, required: bool) -> Option<Receipt> {
        if Instant::now() >= self.expires {
            return Some(Err(400));
        }
        let start = self.used.saturating_sub(3);
        match self.socket.read(&mut self.bytes[self.used..]) {
            Ok(0) => return Some(Err(400)),
            Ok(count) => self.used += count,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return None;
            }
            Err(_) => return Some(Err(400)),
        }
        let data = &self.bytes[..self.used];
        if let Some(offset) = data[start..].windows(4).position(|w| w == b"\r\n\r\n") {
            if start + offset + 4 != self.used {
                return Some(Err(400));
            }
            return Some(parse(data, host, state, issuer, required));
        }
        (self.used == self.bytes.len()).then_some(Err(400))
    }
    fn reply(&mut self, code: u16) {
        let status = match code {
            200 => "200 OK",
            404 => "404 Not Found",
            405 => "405 Method Not Allowed",
            409 => "409 Conflict",
            _ => "400 Bad Request",
        };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'; base-uri 'none'\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{PAGE}",
            PAGE.len()
        );
        // Best effort, nonblocking. A browser write is never authorization.
        let _ = self.socket.write_all(reply.as_bytes());
    }
}

fn parse(data: &[u8], host: &str, state: &str, issuer: &str, required: bool) -> Receipt {
    let mut headers = [httparse::EMPTY_HEADER; 100];
    let mut req = httparse::Request::new(&mut headers);
    if req.parse(data).ok() != Some(httparse::Status::Complete(data.len()))
        || !matches!(req.version, Some(0 | 1))
        || data.windows(2).filter(|w| *w == b"\r\n").count() != req.headers.len() + 2
    {
        return Err(400);
    }
    // Count raw bytes as well as parsed fields. Whitespace removed by
    // httparse must not create extra space in the header budget.
    let line_end = data
        .windows(2)
        .position(|pair| pair == b"\r\n")
        .ok_or(400u16)?;
    if data.len() - (line_end + 2) > LIMIT {
        return Err(400);
    }
    let mut found = false;
    let mut length = false;
    let mut total = 0;
    for h in req.headers.iter() {
        total += h.name.len() + h.value.len() + 8;
        if total > LIMIT {
            return Err(400);
        }
        if h.name.eq_ignore_ascii_case("host") {
            if found || h.value != host.as_bytes() {
                return Err(400);
            }
            found = true;
        } else if h.name.eq_ignore_ascii_case("content-length") {
            if length || h.value != b"0" {
                return Err(400);
            }
            length = true;
        } else if ["transfer-encoding", "upgrade", "expect"]
            .iter()
            .any(|name| h.name.eq_ignore_ascii_case(name))
        {
            return Err(400);
        }
    }
    let target = req.path.ok_or(400u16)?;
    if !found
        || target.len() > LIMIT
        || !target.starts_with('/')
        || target.starts_with("//")
        || target.contains(['#', '\\'])
    {
        return Err(400);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != PATH {
        return Err(404);
    }
    if req.method != Some("GET") {
        return Err(405);
    }
    receipt(query, state, issuer, required)
}

// Decode strictly into a fixed-capacity zeroizing buffer. No URL object,
// provider diagnostic, or unprotected query copy survives this parse.
fn decoded(raw: &str) -> Result<Zeroizing<Vec<u8>>, u16> {
    let mut out = Zeroizing::new(Vec::with_capacity(raw.len().min(8192)));
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let value = match b {
            b'+' => b' ',
            b'%' => {
                let mut nibble = || {
                    bytes
                        .next()
                        .and_then(|v| char::from(v).to_digit(16))
                        .ok_or(400u16)
                };
                (nibble()? * 16 + nibble()?) as u8
            }
            _ => b,
        };
        if value.is_ascii_control() || out.len() == 8192 {
            return Err(400);
        }
        out.push(value);
    }
    std::str::from_utf8(&out).map_err(|_| 400u16)?;
    Ok(out)
}

fn receipt(query: &str, state: &str, issuer: &str, required: bool) -> Receipt {
    const KEYS: [&str; 6] = [
        "code",
        "state",
        "iss",
        "error",
        "error_description",
        "error_uri",
    ];
    let mut seen = [false; 6];
    let mut code = None;
    for entry in query.split('&') {
        let (key, raw) = entry.split_once('=').ok_or(400u16)?;
        let key = decoded(key)?;
        let index = KEYS
            .iter()
            .position(|field| field.as_bytes() == key.as_slice())
            .ok_or(400u16)?;
        if std::mem::replace(&mut seen[index], true) {
            return Err(400);
        }
        let value = decoded(raw)?;
        match index {
            0 | 3 if value.is_empty() => return Err(400),
            0 => {
                code = Some(Zeroizing::new(
                    std::str::from_utf8(&value).map_err(|_| 400u16)?.to_owned(),
                ))
            }
            1 if !bool::from(state.as_bytes().ct_eq(value.as_slice())) => return Err(400),
            2 if value.as_slice() != issuer.as_bytes() => return Err(400),
            _ => {}
        }
    }
    if !seen[1] || required && !seen[2] || seen[0] == seen[3] {
        return Err(400);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bound_code_or_denial_is_a_receipt() {
        let state = "s".repeat(43);
        let host = "127.0.0.1:4321";
        let inspect = |target: &str, authority: &str| {
            let request = format!("GET {target} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
            parse(
                request.as_bytes(),
                host,
                &state,
                "https://issuer.test",
                true,
            )
        };
        let target = format!("{PATH}?state={state}&iss=https%3A%2F%2Fissuer.test");
        let valid = format!("{target}&code=a%2Bb");
        assert!(inspect(&valid, host).is_ok_and(|r| r.is_some_and(|v| v.as_str() == "a+b")));
        assert!(inspect(&format!("{target}&error=denied"), host).is_ok_and(|r| r.is_none()));
        assert!(inspect(&valid, "localhost:4321").is_err());
        for bad in [
            format!("{valid}&%63ode=b"),
            format!("{valid}&error=x"),
            format!("{valid}&extra=x"),
            format!("{target}&code=%0A"),
            format!("{target}&code=%ff"),
            format!("{target}&code={}", "a".repeat(8193)),
            valid.replace("issuer.test", "other.test"),
            valid.replace(&state, "wrong"),
        ] {
            assert!(inspect(&bad, host).is_err());
        }
    }
}
