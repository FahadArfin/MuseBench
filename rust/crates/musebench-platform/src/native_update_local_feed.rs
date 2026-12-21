use super::{manifest, Identity};
use crate::ordinary_profile::OrdinaryControlPeer;
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalFeedError {
    InvalidInput,
    OwnerUnavailable,
    Unavailable,
    ManifestMismatch,
    InvalidMetadata,
    StageRejected,
}

pub struct LocalFeedReview {
    port: u16,
    pid: u32,
    peer: OrdinaryControlPeer,
    image: String,
    pin: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
pub struct LocalFeedResult {
    pub version: String,
    pub newer: bool,
    pub commit: String,
}

impl LocalFeedReview {
    /// Pins a user-reviewed local process and release-manifest digest for one check.
    pub fn review(port: &str, sha256: &str) -> Result<Self, LocalFeedError> {
        let number: u16 = port.parse().map_err(|_| LocalFeedError::InvalidInput)?;
        if number == 0 || number.to_string() != port || sha256.len() != 64 || !sha256.is_ascii() {
            return Err(LocalFeedError::InvalidInput);
        }
        let mut pin = [0u8; 32];
        for (slot, pair) in pin.iter_mut().zip(sha256.as_bytes().chunks_exact(2)) {
            *slot = u8::from_str_radix(
                std::str::from_utf8(pair).map_err(|_| LocalFeedError::InvalidInput)?,
                16,
            )
            .map_err(|_| LocalFeedError::InvalidInput)?;
            if !pair.iter().all(u8::is_ascii_hexdigit) {
                return Err(LocalFeedError::InvalidInput);
            }
        }
        let (peer, pid, image) = OrdinaryControlPeer::review_loopback_listener(number)
            .map_err(|_| LocalFeedError::OwnerUnavailable)?;
        Ok(Self {
            port: number,
            pid,
            peer,
            image,
            pin,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn image(&self) -> &str {
        &self.image
    }
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn check(self, installed: &Identity) -> Result<LocalFeedResult, LocalFeedError> {
        self.prepare(installed).map(|(result, _)| result)
    }

    pub fn prepare(
        self,
        installed: &Identity,
    ) -> Result<(LocalFeedResult, Option<LocalStageReview>), LocalFeedError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let release = self.get("release-manifest.json", 128 * 1024, deadline)?;
        if Sha256::digest(&release).as_slice() != self.pin {
            return Err(LocalFeedError::ManifestMismatch);
        }
        let latest = self.get("latest.yml", 64 * 1024, deadline)?;
        let native = self.get("native-manifest.json", 16 * 1024 * 1024, deadline)?;
        let (metadata, commit) = manifest::inspect(&latest, &native, &release)
            .map_err(|_| LocalFeedError::InvalidMetadata)?;
        let result = LocalFeedResult {
            newer: metadata.candidate.numbers > installed.numbers,
            version: metadata.candidate.version.clone(),
            commit,
        };
        let stage = result.newer.then_some(LocalStageReview {
            feed: self,
            download: metadata,
        });
        Ok((result, stage))
    }

    fn get(&self, name: &str, limit: usize, deadline: Instant) -> Result<Vec<u8>, LocalFeedError> {
        let mut stream = self.open(name, limit, deadline)?;
        let mut body = Vec::new();
        stream
            .read_to_end(&mut body)
            .map_err(|_| LocalFeedError::InvalidMetadata)?;
        if body.is_empty() {
            return Err(LocalFeedError::InvalidMetadata);
        }
        Ok(body)
    }
    fn open(&self, name: &str, limit: usize, deadline: Instant) -> Result<Body, LocalFeedError> {
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port);
        let mut connection = TcpStream::connect_timeout(&address.into(), time_left(deadline)?)
            .map_err(|_| LocalFeedError::Unavailable)?;
        let port = connection
            .local_addr()
            .map_err(|_| LocalFeedError::Unavailable)?
            .port();
        let ownership_deadline = deadline.min(Instant::now() + Duration::from_millis(350));
        while !self.peer.check_socket(port) {
            if Instant::now() >= ownership_deadline {
                return Err(LocalFeedError::OwnerUnavailable);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        connection
            .set_write_timeout(Some(time_left(deadline)?))
            .map_err(|_| LocalFeedError::Unavailable)?;
        write!(connection, "GET /{name} HTTP/1.1\r\nHost: {address}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n")
            .map_err(|_| LocalFeedError::Unavailable)?;

        let mut input = BufReader::new(TimedSocket {
            socket: connection,
            deadline,
        });
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            let room = 16384 - header.len();
            if room == 0
                || (&mut input)
                    .take(room as u64)
                    .read_until(b'\n', &mut header)
                    .map_err(|_| LocalFeedError::Unavailable)?
                    == 0
            {
                return Err(LocalFeedError::InvalidMetadata);
            }
        }
        let mut fields = [httparse::EMPTY_HEADER; 48];
        let mut parsed = httparse::Response::new(&mut fields);
        if parsed
            .parse(&header)
            .map_err(|_| LocalFeedError::InvalidMetadata)?
            != httparse::Status::Complete(header.len())
            || parsed.code != Some(200)
        {
            return Err(LocalFeedError::InvalidMetadata);
        }
        let mut length = None;
        for field in parsed.headers {
            if field.name.eq_ignore_ascii_case("Content-Length") {
                let value = std::str::from_utf8(field.value)
                    .map_err(|_| LocalFeedError::InvalidMetadata)?;
                if value.is_empty()
                    || !value.bytes().all(|c| c.is_ascii_digit())
                    || length.is_some()
                {
                    return Err(LocalFeedError::InvalidMetadata);
                }
                length = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| LocalFeedError::InvalidMetadata)?,
                );
            } else if field.name.eq_ignore_ascii_case("Transfer-Encoding")
                || field.name.eq_ignore_ascii_case("Content-Encoding")
                    && !field.value.eq_ignore_ascii_case(b"identity")
            {
                return Err(LocalFeedError::InvalidMetadata);
            }
        }
        if length.is_some_and(|n| n > limit) {
            return Err(LocalFeedError::InvalidMetadata);
        }
        Ok(Body {
            input,
            remaining: length.unwrap_or(limit),
            declared: length.is_some(),
        })
    }
}

struct TimedSocket {
    socket: TcpStream,
    deadline: Instant,
}
impl Read for TimedSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = time_left(self.deadline).map_err(|_| io::ErrorKind::TimedOut)?;
        self.socket.set_read_timeout(Some(remaining))?;
        self.socket.read(buf)
    }
}
struct Body {
    input: BufReader<TimedSocket>,
    remaining: usize,
    declared: bool,
}
impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            if !self.declared && !self.input.fill_buf()?.is_empty() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(0);
        }
        let cap = self.remaining.min(buf.len());
        let n = self.input.read(&mut buf[..cap])?;
        if n == 0 && self.declared {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.remaining -= n;
        Ok(n)
    }
}

pub struct LocalStageReview {
    feed: LocalFeedReview,
    download: super::Download,
}
impl LocalStageReview {
    pub fn stage(self, fixture: &std::path::Path) -> Result<std::path::PathBuf, LocalFeedError> {
        use crate::storage::{FixtureCapability, LeaseMode, ProfileLease};
        use std::path::{Component, Prefix};
        if !fixture.is_absolute()
            || !matches!(fixture.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(LocalFeedError::StageRejected);
        }
        let fixture =
            FixtureCapability::open(fixture).map_err(|_| LocalFeedError::StageRejected)?;
        let lease = ProfileLease::acquire(fixture, LeaseMode::Snapshot)
            .map_err(|_| LocalFeedError::StageRejected)?;
        let name = format!(
            "MuseBench-Native-Experimental-Setup-{}.exe",
            self.download.candidate.version
        );
        let size = usize::try_from(self.download.expected_bytes)
            .map_err(|_| LocalFeedError::InvalidMetadata)?;
        let mut stream = self
            .feed
            .open(&name, size, Instant::now() + Duration::from_secs(120))?;
        let stage = lease
            .new_stage()
            .map_err(|_| LocalFeedError::StageRejected)?;
        let verified = super::stage_fixture(&lease, &stage, self.download, &mut stream, |_| {})
            .map_err(|_| LocalFeedError::StageRejected)?;
        Ok(verified.path.clone())
    }
}

fn time_left(deadline: Instant) -> Result<Duration, LocalFeedError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(LocalFeedError::Unavailable)
}

#[cfg(test)]
#[path = "native_update_local_feed_test.rs"]
mod tests;
