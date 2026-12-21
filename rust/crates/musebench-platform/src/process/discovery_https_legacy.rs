//! Legacy HTTP+SSE is admitted only by the owner's explicit initial transport
//! fallback. Retain one TLS stream and exactly one server-selected POST path.
use super::*;
use std::future::Future;
use tokio::runtime::Runtime;

pub(in super::super) struct Legacy {
    endpoint: Zeroizing<String>,
    deadline: Instant,
    stream: Option<Stream>,
}

struct Stream {
    incoming: Incoming,
    _sender: http1::SendRequest<Full<Bytes>>,
    reader: Reader,
    driver: Driver,
}

// Timed-out OS DNS resolution owns its public-web semaphore permit until it
// finishes. Never hold up cancellation waiting for that resolver thread.
struct Driver(Option<Runtime>);
impl Drop for Driver {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_timeout(Duration::ZERO);
        }
    }
}

impl Driver {
    fn poll<T>(
        &self,
        future: impl Future<Output = Checked<T>>,
        deadline: Instant,
        current: &dyn Fn() -> bool,
    ) -> Checked<T> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(FAILED);
        }
        self.0.as_ref().ok_or(FAILED)?.block_on(async {
            let mut pending = std::pin::pin!(future);
            while Instant::now() < deadline && current() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                if let Ok(result) =
                    tokio::time::timeout(left.min(Duration::from_millis(20)), pending.as_mut())
                        .await
                {
                    if current() && Instant::now() < deadline {
                        return result;
                    }
                    break;
                }
            }
            Err(FAILED)
        })
    }
}

impl Legacy {
    pub(in super::super) fn connect(
        url: &str,
        preferences: &Value,
        deadline: Instant,
        current: &dyn Fn() -> bool,
        bearer: Option<&str>,
    ) -> Checked<Self> {
        if Instant::now() >= deadline || !current() || tokio::runtime::Handle::try_current().is_ok()
        {
            return Err(FAILED);
        }
        let (base, req) = prepare(url, preferences, &[], Operation::LegacyStream(bearer))?;
        let driver = Driver(Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| FAILED)?,
        ));
        let live = || Instant::now() < deadline && current() && Instant::now() < deadline;
        let (response, sender) =
            driver.poll(send_once(&base, req, &live, false), deadline, current)?;
        match response.status().as_u16() {
            200 => {}
            300..=399 => return Err("DISCOVERY_REDIRECT"),
            401 | 403 => return Err("DISCOVERY_AUTHORIZATION"),
            _ => return Err(INVALID),
        }
        let headers = response.headers();
        check_headers(headers, MAX_BODY)?;
        if headers.contains_key(SESSION)
            || !event_stream(field(headers, "content-type")?.ok_or(INVALID)?)
        {
            return Err(INVALID);
        }
        let mut stream = Stream {
            incoming: response.into_body(),
            _sender: sender,
            reader: Reader::default(),
            driver,
        };
        let event = stream.next(deadline, current)?;
        let endpoint = resolve(&base, &event)?;
        // No request has been submitted. A second endpoint or an already
        // buffered reply cannot be associated with a future request.
        stream.reader.expect_boundary()?;
        if !live() {
            return Err(FAILED);
        }
        Ok(Self {
            endpoint,
            deadline,
            stream: Some(stream),
        })
    }

    pub(in super::super) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    // The legacy GET can deliver multiple frames together. Only progress
    // and the current reply belong to a request already sent.
    pub(in super::super) fn finish_reply(&mut self) -> Checked<()> {
        self.stream.as_mut().ok_or(FAILED)?.reader.expect_boundary()
    }

    pub(in super::super) fn reply(
        &mut self,
        current: &dyn Fn() -> bool,
    ) -> Checked<Zeroizing<Vec<u8>>> {
        // Any cancellation, EOF, second endpoint, or framing error consumes
        // the connection. It cannot be resumed, reconnected, or replayed.
        let mut stream = self.stream.take().ok_or(FAILED)?;
        let event = stream.next(self.deadline, current)?;
        if !matches!(fields(&event)?.0, None | Some("") | Some("message")) {
            return Err(INVALID);
        }
        self.stream = Some(stream);
        Ok(event)
    }
}

pub(in super::super) fn post_legacy(
    stream: &Legacy,
    headers: &Value,
    body: &[u8],
    deadline: Instant,
    current: &dyn Fn() -> bool,
    bearer: Option<&str>,
) -> Checked<Response> {
    if body.is_empty()
        || body.len() > 262_144
        || headers.as_object().is_none_or(|h| {
            h.iter().any(|(k, v)| {
                !k.eq_ignore_ascii_case(VERSION)
                    && !v.as_str().is_some_and(|text| public_header(k, text))
            })
        })
    {
        return Err(REJECTED);
    }
    // Keep the GET driver running during the acknowledgment. The POST
    // still gets its own freshly pinned, same-origin TLS connection.
    let active = stream.stream.as_ref().ok_or(FAILED)?;
    let operation = Operation::LegacyPost(bearer);
    let (url, request) = prepare(stream.endpoint(), headers, body, operation)?;
    let deadline = deadline.min(stream.deadline);
    let live = || Instant::now() < deadline && current() && Instant::now() < deadline;
    active.driver.poll(
        request_once(&url, request, &live, operation),
        deadline,
        current,
    )
}

fn event_stream(content_type: &str) -> bool {
    let mut parts = content_type.split(';');
    if !parts
        .next()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("text/event-stream"))
    {
        return false;
    }
    if let Some(param) = parts.next() {
        let Some((key, value)) = param.split_once('=') else {
            return false;
        };
        if !key.trim().eq_ignore_ascii_case("charset")
            || !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "utf-8" | "\"utf-8\""
            )
        {
            return false;
        }
    }
    parts.next().is_none()
}

// Validate the literal URL before parsing, then compare the parsed origins.
// Only the opaque sessionId is permitted to travel as a query parameter.
fn resolve(base: &Url, event: &[u8]) -> Checked<Zeroizing<String>> {
    let (kind, data) = fields(event)?;
    if kind != Some("endpoint") || data.len() != 1 {
        return Err(INVALID);
    }
    let raw = data[0];
    if raw.is_empty()
        || raw.len() > 16_384
        || !raw.is_ascii()
        || raw
            .bytes()
            .any(|b| b <= 32 || matches!(b, 127 | b'\\' | b'#' | b'@'))
    {
        return Err(INVALID);
    }
    let target = base.join(raw).map_err(|_| INVALID)?;
    if target.origin() != base.origin()
        || target.scheme() != "https"
        || target.port().is_some()
        || target.fragment().is_some()
        || target.password().is_some()
        || !target.username().is_empty()
        || target.as_str().len() > 16_384
        || target.path().starts_with("//")
    {
        return Err(INVALID);
    }
    let (key, value) = target
        .query()
        .and_then(|q| q.split_once('='))
        .ok_or(INVALID)?;
    if !key.eq_ignore_ascii_case("sessionId")
        || !(1..=1024).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return Err(INVALID);
    }
    Ok(Zeroizing::new(String::from(target)))
}

fn fields(event: &[u8]) -> Checked<(Option<&str>, Vec<&str>)> {
    let text = std::str::from_utf8(event).map_err(|_| INVALID)?;
    let mut kind = None;
    let mut data = Vec::new();
    for line in text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .split(['\n', '\r'])
    {
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let (key, raw) = line.split_once(':').unwrap_or((line, ""));
        let value = raw.strip_prefix(' ').unwrap_or(raw);
        match key {
            "event" if kind.is_none() => kind = Some(value),
            "data" => data.push(value),
            "id" | "retry" => {} // No Last-Event-ID or reconnect timer.
            _ => return Err(INVALID),
        }
    }
    Ok((kind, data))
}

impl Stream {
    fn next(
        &mut self,
        deadline: Instant,
        current: &dyn Fn() -> bool,
    ) -> Checked<Zeroizing<Vec<u8>>> {
        self.driver.poll(
            self.reader.read(&mut self.incoming, deadline, current),
            deadline,
            current,
        )
    }
}

#[derive(Default)]
struct Reader {
    received: Zeroizing<Vec<u8>>,
    at: usize,
    line: usize,
    start: usize,
    cr: bool,
    count: usize,
}
impl Reader {
    async fn read(
        &mut self,
        body: &mut Incoming,
        deadline: Instant,
        current: &dyn Fn() -> bool,
    ) -> Checked<Zeroizing<Vec<u8>>> {
        if self.received.capacity() == 0 {
            self.received.reserve_exact(MAX_BODY);
        }
        while Instant::now() < deadline && current() {
            if let Some(event) = self.next_event()? {
                return Ok(event);
            }
            let frame = body.frame().await.ok_or(FAILED)?.map_err(|_| FAILED)?;
            let data = frame.into_data().map_err(|_| INVALID)?;
            if data.len() > MAX_BODY - self.received.len() {
                return Err(INVALID);
            }
            self.received.extend_from_slice(&data);
        }
        Err(FAILED)
    }

    fn expect_boundary(&mut self) -> Checked<()> {
        if self.next_event()?.is_some() {
            return Err(INVALID);
        }
        // A fragment of a future reply must not become part of the next
        // request. Allow split line endings and unfinished keepalive comments.
        for line in self.received[self.start..].split(|b| matches!(b, b'\r' | b'\n')) {
            if !line.is_empty() && !line.starts_with(b":") {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    fn next_event(&mut self) -> Checked<Option<Zeroizing<Vec<u8>>>> {
        // Keep the cursor across reads, including a split CRLF and any
        // subsequent event that happened to arrive in the same HTTP chunk.
        while self.at < self.received.len() {
            let i = self.at;
            let b = self.received[i];
            self.at += 1;
            if self.cr && b == b'\n' {
                if self.start == i {
                    self.start = self.at;
                }
                self.line = self.at;
                self.cr = false;
                continue;
            }
            if self.at - self.start > MAX_FRAME {
                return Err(INVALID);
            }
            self.cr = b == b'\r';
            if !matches!(b, b'\r' | b'\n') {
                continue;
            }
            let blank = i == self.line;
            self.line = self.at;
            if !blank {
                continue;
            }
            self.count += 1;
            if self.count > 128 {
                return Err(INVALID);
            }
            if self.cr && self.received.get(self.at) == Some(&b'\n') {
                self.at += 1;
                self.line = self.at;
                self.cr = false;
                if self.at - self.start > MAX_FRAME {
                    return Err(INVALID);
                }
            }
            let start = std::mem::replace(&mut self.start, self.at);
            let raw = &mut self.received[start..self.at];
            let (kind, data) = fields(raw)?;
            if data.is_empty() {
                if kind.is_some() {
                    return Err(INVALID);
                }
                raw.zeroize();
                continue;
            }
            if data.iter().all(|s| s.trim().is_empty()) {
                return Err(INVALID);
            }
            let result = Zeroizing::new(raw.to_vec());
            raw.zeroize();
            return Ok(Some(result));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_legacy_reply_never_seeds_a_future_exchange() {
        for suffix in [
            b"data: {".as_slice(),
            b"data: {}\r\n\r\n",
            b": keepalive\nevent: endpoint",
        ] {
            let mut reader = Reader::default();
            reader.received.extend_from_slice(b"data: {}\r\n\r\n");
            reader.received.extend_from_slice(suffix);
            assert!(reader.next_event().unwrap().is_some());
            assert!(reader.expect_boundary().is_err());
        }
        let mut reader = Reader::default();
        reader.received.extend_from_slice(b"data: {}\r\n\r");
        assert!(reader.next_event().unwrap().is_some());
        reader.expect_boundary().unwrap();
        reader.received.extend_from_slice(b"\n: heartbeat");
        reader.expect_boundary().unwrap();
        reader.received.extend_from_slice(b"\n\ndata: second\n\n");
        let next = reader.next_event().unwrap().unwrap();
        assert_eq!(&next[..], b"data: second\n\n");
        reader.expect_boundary().unwrap();
    }

    #[test]
    fn discovery_legacy_endpoint_is_pinned_across_chunk_boundaries() {
        let base = Url::parse("https://tools.example/sse").unwrap();
        let mut reader = Reader::default();
        reader
            .received
            .extend_from_slice(b": ping\r\n\r\nevent: endpoint\r");
        assert!(reader.next_event().unwrap().is_none());
        reader
            .received
            .extend_from_slice(b"\ndata: /messages?sessionId=one_2\r\n\r\n");
        let event = reader.next_event().unwrap().unwrap();
        let endpoint = resolve(&base, &event).unwrap();
        assert_eq!(
            endpoint.as_str(),
            "https://tools.example/messages?sessionId=one_2"
        );
        let (_, request) = prepare(
            &endpoint,
            &serde_json::json!({}),
            b"{}",
            Operation::LegacyPost(None),
        )
        .unwrap();
        assert_eq!(request.uri().query(), Some("sessionId=one_2"));
        assert!(prepare(
            &endpoint,
            &serde_json::json!({}),
            b"{}",
            Operation::Post(None)
        )
        .is_err());
        for path in [
            "//elsewhere.example/messages?sessionId=one",
            "/messages?sessionId=one&sessionId=two",
            "/messages?sessionId=one%26extra",
            "/messages?sessionId=",
            "/messages?sessionId=one#fragment",
            "/messages",
        ] {
            let data = format!("event: endpoint\ndata: {path}\n\n");
            assert!(resolve(&base, data.as_bytes()).is_err());
        }
    }
}
