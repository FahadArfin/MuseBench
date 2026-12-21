use super::guest_transport::GuestError;
use std::{
    ffi::c_void,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        family: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
    fn QueryFullProcessImageNameW(
        handle: *mut c_void,
        flags: u32,
        buffer: *mut u16,
        size: *mut u32,
    ) -> i32;
}
struct Row {
    state: u32,
    local_addr: u32,
    local_port: u16,
    remote_addr: u32,
    remote_port: u16,
    pid: u32,
}

// MIB_TCPTABLE_OWNER_PID has a DWORD count followed by six DWORDs per row.
// Query only IPv4; consume only the reviewed loopback listener or socket tuple.
fn owner_pid(port: u16, client: Option<u16>) -> Result<Option<u32>, GuestError> {
    const INSUFFICIENT: u32 = 122;
    const LOCAL: u32 = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut count = 0;
    let mut words = Vec::<u32>::new();
    for _ in 0..4 {
        let pointer = if words.is_empty() {
            std::ptr::null_mut()
        } else {
            words.as_mut_ptr().cast()
        };
        let status = unsafe { GetExtendedTcpTable(pointer, &mut count, 0, 2, 5, 0) };
        if status == INSUFFICIENT {
            if count < 4 || count > 4 * 1024 * 1024 {
                return Err(GuestError::Unavailable);
            }
            words.resize((count as usize).div_ceil(4), 0);
            continue;
        }
        if status != 0 || words.is_empty() {
            return Err(GuestError::Unavailable);
        }
        let length = words[0] as usize;
        let required = 1usize
            .checked_add(length.checked_mul(6).ok_or(GuestError::Unavailable)?)
            .ok_or(GuestError::Unavailable)?;
        if required > words.len() || required * 4 > count as usize {
            return Err(GuestError::Unavailable);
        }
        let mut pid = None;
        for row in words[1..required].chunks_exact(6) {
            let row = Row {
                state: row[0],
                local_addr: row[1],
                local_port: u16::from_be(row[2] as u16),
                remote_addr: row[3],
                remote_port: u16::from_be(row[4] as u16),
                pid: row[5],
            };
            if row.local_port != port {
                continue;
            }
            let selected = match client {
                None => row.state == 2 && (row.local_addr == LOCAL || row.local_addr == 0),
                Some(client) => {
                    row.state == 5
                        && row.local_addr == LOCAL
                        && row.remote_addr == LOCAL
                        && row.remote_port == client
                }
            };
            if selected {
                // A wildcard listener is not an exclusively loopback host.
                if row.local_addr == 0 || row.pid == 0 || pid.replace(row.pid).is_some() {
                    return Err(GuestError::Denied);
                }
            }
        }
        return Ok(pid);
    }
    Err(GuestError::Unavailable)
}

#[derive(Debug)]
pub(super) enum Peer {
    Local(LocalPeer),
    Https(String),
}
impl Peer {
    pub(super) fn review_origin(origin: &str) -> Result<Self, GuestError> {
        if super::guest_transport::canonical_origin(origin).as_deref() != Some(origin) {
            return Err(GuestError::Invalid);
        }
        if origin.starts_with("https://") { return Ok(Self::Https(origin.to_owned())); }
        let port = origin.strip_prefix("http://127.0.0.1:").and_then(|s|s.parse().ok()).ok_or(GuestError::Invalid)?;
        Self::review(port)
    }
    pub(super) fn review(port: u16) -> Result<Self, GuestError> {
        LocalPeer::review(port).map(Self::Local)
    }
    pub(super) fn label(&self) -> String {
        match self {
            Self::Local(peer) => peer.label(),
            Self::Https(_) => "HTTPS · certificate checked on connection".into(),
        }
    }
    pub(super) fn allows(&self, origin: &str) -> bool {
        match self {
            Self::Local(peer) => origin == format!("http://127.0.0.1:{}",peer.port),
            Self::Https(host) => origin == host,
        }
    }
    pub(super) fn check(&self, stream: &TcpStream) -> Result<(), GuestError> {
        match self {
            Self::Local(peer) => peer.check(stream),
            Self::Https(_) => Err(GuestError::Denied),
        }
    }
}

#[derive(Debug)]
pub(super) struct LocalPeer {
    port: u16,
    pid: u32,
    process: OwnedHandle,
    name: String,
}
impl LocalPeer {
    pub(super) fn review(port: u16) -> Result<Self, GuestError> {
        let pid = owner_pid(port, None)?.ok_or(GuestError::Unavailable)?;
        let raw = unsafe { OpenProcess(0x0010_0000 | 0x1000, 0, pid) };
        if raw.is_null() {
            return Err(GuestError::Unavailable);
        }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buf = vec![0; 32768];
        let mut n = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut n)
        } == 0
        {
            return Err(GuestError::Unavailable);
        }
        let path = String::from_utf16(&buf[..n as usize]).map_err(|_| GuestError::Unavailable)?;
        let name = std::path::Path::new(&path)
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| !s.is_empty() && s.len() <= 512)
            .ok_or(GuestError::Unavailable)?
            .to_string();
        let peer = Self {
            port,
            pid,
            process,
            name,
        };
        if !peer.live() || owner_pid(port, None)? != Some(pid) {
            return Err(GuestError::Denied);
        }
        Ok(peer)
    }
    pub(super) fn label(&self) -> String {
        format!("{} (process {})", self.name, self.pid)
    }
    fn live(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == 258 }
    }
    pub(super) fn check(&self, stream: &TcpStream) -> Result<(), GuestError> {
        let (Ok(SocketAddr::V4(server)), Ok(SocketAddr::V4(client))) =
            (stream.peer_addr(), stream.local_addr())
        else {
            return Err(GuestError::Denied);
        };
        if *server.ip() != Ipv4Addr::LOCALHOST
            || *client.ip() != Ipv4Addr::LOCALHOST
            || server.port() != self.port
        {
            return Err(GuestError::Denied);
        }
        let deadline = Instant::now() + Duration::from_millis(400);
        loop {
            if !self.live() {
                return Err(GuestError::Denied);
            }
            match owner_pid(self.port, Some(client.port()))? {
                Some(pid) if pid == self.pid && self.live() => return Ok(()),
                Some(_) => return Err(GuestError::Denied),
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                None => return Err(GuestError::Unavailable),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        process::{Command, Stdio},
    };
    #[test]
    fn guest_review_rejects_another_process_on_the_same_loopback_port() {
        let initial = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = initial.local_addr().unwrap().port();
        let reviewed = Peer::review(port).unwrap();
        let client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let accepted = initial.accept().unwrap().0;
        reviewed.check(&client).unwrap();
        drop(client);
        drop(accepted);
        drop(initial);
        let mut child=Command::new("node").args(["--input-type=module","-e",
            "import net from 'node:net'; const sockets=new Set();const srv=net.createServer(s=>{sockets.add(s);s.on('close',()=>sockets.delete(s));});srv.listen(Number(process.argv[1]),'127.0.0.1',()=>console.log('ready'));process.stdin.resume();process.stdin.on('end',()=>{for(const s of sockets)s.destroy();srv.close();});"])
            .arg(port.to_string()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let connected = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
        let connected_ok = connected.is_ok();
        let accepted = connected
            .as_ref()
            .ok()
            .is_some_and(|socket| reviewed.check(socket).is_ok());
        drop(connected);
        drop(child.stdin.take());
        let status = child.wait().unwrap();
        assert_eq!(line.trim(), "ready");
        assert!(status.success());
        assert!(connected_ok);
        assert!(!accepted);
    }
}
