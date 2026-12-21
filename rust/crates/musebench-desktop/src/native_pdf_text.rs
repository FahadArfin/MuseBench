//! Fixed native PDF text operation. The child receives one held document on stdin, without a path.
use crate::native_pdf_glyphs::{ERROR, Found, MAX_INPUT, MAX_REPLY, Page};
use std::{
    io::{Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};
pub(crate) const FLAG: &str = "--native-pdf-text-stdio";
fn read_u32(input: &mut impl Read) -> Result<u32, &'static str> {
    let mut field = [0; 4];
    input.read_exact(&mut field).map_err(|_| ERROR)?;
    Ok(u32::from_le_bytes(field))
}
pub(crate) fn stdio() -> Result<(), &'static str> {
    let mut input = std::io::stdin().lock();
    let index = read_u32(&mut input)? as usize;
    let count = read_u32(&mut input)? as usize;
    let len = read_u32(&mut input)? as usize;
    let after = read_u32(&mut input)?;
    let query_len = read_u32(&mut input)? as usize;
    if query_len > 1024 {
        return Err(ERROR);
    }
    // The parent assigns its dedicated bounded Job before sending the header.
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
            None,
        )
    }
    .map_err(|_| ERROR)?;
    let required = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_TIME
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    if !limits.BasicLimitInformation.LimitFlags.contains(required)
        || limits.BasicLimitInformation.ActiveProcessLimit != 1
        || limits.BasicLimitInformation.PerProcessUserTimeLimit > 8 * 10_000_000
        || limits.ProcessMemoryLimit > 384 * 1024 * 1024
    {
        return Err(ERROR);
    }
    let mut query = vec![0; query_len];
    input.read_exact(&mut query).map_err(|_| ERROR)?;
    let query = std::str::from_utf8(&query).map_err(|_| ERROR)?;
    if len == 0 || len > MAX_INPUT || index >= count || count > 1000 {
        return Err(ERROR);
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes).map_err(|_| ERROR)?;
    let mut end = [0; 1];
    if input.read(&mut end).map_err(|_| ERROR)? != 0 {
        return Err(ERROR);
    }
    let page = Page::request(
        bytes,
        index,
        count,
        query,
        (after != u32::MAX).then_some(after as usize),
    )?;
    let data = serde_json::to_vec(&page).map_err(|_| ERROR)?;
    if data.len() > MAX_REPLY {
        return Err(ERROR);
    }
    std::io::stdout().lock().write_all(&data).map_err(|_| ERROR)
}
fn job() -> Result<OwnedHandle, &'static str> {
    unsafe {
        let handle = CreateJobObjectW(None, None).map_err(|_| ERROR)?;
        let owner = OwnedHandle::from_raw_handle(handle.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_PROCESS_TIME
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.BasicLimitInformation.PerProcessUserTimeLimit = 8 * 10_000_000;
        limits.ProcessMemoryLimit = 384 * 1024 * 1024;
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .map_err(|_| ERROR)?;
        Ok(owner)
    }
}
// Closing the job terminates assigned processes. Never wait synchronously in
// Drop, including when assignment failed or termination cannot be confirmed.
struct Process {
    child: Child,
    job: OwnedHandle,
}
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(HANDLE(self.job.as_raw_handle()), 2);
        }
        let _ = self.child.kill();
    }
}

// Pipe workers own their handles. A missing reply or unconfirmed exit is
// failure, and the caller never joins a potentially blocked pipe worker.
fn collect_reply(
    deadline: Instant,
    mut live: impl FnMut() -> bool,
    mut exited: impl FnMut() -> Result<Option<bool>, ()>,
    sent: &std::sync::mpsc::Receiver<Result<(), &'static str>>,
    received: &std::sync::mpsc::Receiver<Result<Vec<u8>, &'static str>>,
) -> Result<Vec<u8>, &'static str> {
    use std::sync::mpsc::TryRecvError;
    let mut sent_ok = false;
    let mut reply = None;
    loop {
        if !live() || Instant::now() >= deadline {
            return Err(ERROR);
        }
        let status = exited().map_err(|_| ERROR)?;
        if status == Some(false) { return Err(ERROR); }
        if !sent_ok {
            match sent.try_recv() {
                Ok(result) => { result?; sent_ok = true; }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err(ERROR),
            }
        }
        if reply.is_none() {
            match received.try_recv() {
                Ok(result) => reply = Some(result?),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err(ERROR),
            }
        }
        if status == Some(true) && sent_ok && reply.is_some() {
            return reply.ok_or(ERROR);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}
// The all-ones wire value means no cursor; never silently truncate or alias a cursor.
fn encode_after(after: Option<usize>) -> Result<u32, &'static str> {
    match after {
        None => Ok(u32::MAX),
        Some(value) => u32::try_from(value).ok().filter(|n| *n != u32::MAX).ok_or(ERROR),
    }
}

pub(crate) fn request(
    package: &crate::ordinary_payload::OrdinaryPayload,
    input: Arc<[u8]>,
    page: usize,
    count: usize,
    query: &str,
    after: Option<usize>,
    live: impl FnMut() -> bool,
) -> Result<Option<Found>, &'static str> {
    let after = encode_after(after)?;
    let image = package.app_image();
    let current = std::env::current_exe().map_err(|_| ERROR)?;
    if std::fs::canonicalize(&image).map_err(|_| ERROR)?
        != std::fs::canonicalize(current).map_err(|_| ERROR)?
        || input.len() > MAX_INPUT
        || page >= count
        || count > 1000
        || query.len() > 1024
    {
        return Err(ERROR);
    }
    let job = job()?;
    let cwd = image.parent().ok_or(ERROR)?;
    let mut cmd = Command::new(&image);
    cmd.arg(FLAG)
        .current_dir(cwd)
        .env_clear()
        .env("PDF_OXIDE_MAX_DECOMPRESS_MB", "32")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000);
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    let child = cmd.spawn().map_err(|_| ERROR)?;
    let mut process = Process { child, job };
    unsafe {
        AssignProcessToJobObject(
            HANDLE(process.job.as_raw_handle()), HANDLE(process.child.as_raw_handle()),
        ).map_err(|_| ERROR)?;
    }
    let mut writer = process.child.stdin.take().ok_or(ERROR)?;
    let reader = process.child.stdout.take().ok_or(ERROR)?;
    let query = query.to_owned();
    let (send_done, sent) = std::sync::mpsc::sync_channel(1);
    let (receive_done, received) = std::sync::mpsc::sync_channel(1);
    let deadline = Instant::now() + Duration::from_secs(12);
    std::thread::Builder::new().name("pdf-text-input".into()).spawn(move || {
        let result = (|| {
            for n in [page as u32, count as u32, input.len() as u32, after, query.len() as u32] {
                writer.write_all(&n.to_le_bytes()).map_err(|_| ERROR)?;
            }
            writer.write_all(query.as_bytes()).map_err(|_| ERROR)?;
            writer.write_all(&input).map_err(|_| ERROR)
        })();
        drop(writer);
        let _ = send_done.send(result);
    }).map_err(|_| ERROR)?;
    std::thread::Builder::new().name("pdf-text-output".into()).spawn(move || {
        let result = (|| {
            let mut data = Vec::new();
            reader.take(MAX_REPLY as u64 + 1).read_to_end(&mut data).map_err(|_| ERROR)?;
            if data.len() > MAX_REPLY { return Err(ERROR); }
            Ok(data)
        })();
        let _ = receive_done.send(result);
    }).map_err(|_| ERROR)?;
    let data = collect_reply(deadline, live, || {
        process.child.try_wait().map(|status| status.map(|s| s.success())).map_err(|_| ())
    }, &sent, &received)?;
    serde_json::from_slice(&data).map_err(|_| ERROR)
}

pub(crate) fn dispatch() -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != FLAG) {
        return false;
    }
    let success = args.len() == 1
        && std::env::current_exe()
            .ok()
            .and_then(|image| {
                crate::ordinary_payload::OrdinaryPayload::for_window(&image, &[FLAG.to_owned()])
                    .ok()
            })
            .is_some_and(|_package| stdio().is_ok());
    if !success {
        std::process::exit(2)
    }
    true
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn cursor_wire_encoding_rejects_reserved_and_out_of_range_values() {
        assert_eq!(encode_after(None), Ok(u32::MAX));
        assert_eq!(encode_after(Some(0)), Ok(0));
        assert_eq!(encode_after(Some((u32::MAX - 1) as usize)), Ok(u32::MAX - 1));
        assert!(encode_after(Some(u32::MAX as usize)).is_err());
        if let Some(too_large) = (u32::MAX as usize).checked_add(1) {
            assert!(encode_after(Some(too_large)).is_err());
        }
    }
}
#[cfg(test)]
mod reply_tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[::core::prelude::v1::test]
    fn pdf_reply_requires_confirmed_exit_and_both_pipe_results() {
        let (tx, sent) = sync_channel(1);
        let (rx, received) = sync_channel(1);
        tx.send(Ok(())).unwrap();
        rx.send(Ok(vec![1, 2])).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        assert_eq!(collect_reply(deadline, || true, || Ok(Some(true)), &sent, &received), Ok(vec![1, 2]));

        let (tx, sent) = sync_channel(1);
        let (_rx, received) = sync_channel(1);
        tx.send(Ok(())).unwrap();
        assert!(collect_reply(Instant::now(), || true, || Ok(None), &sent, &received).is_err());
        assert!(collect_reply(deadline, || false, || Ok(None), &sent, &received).is_err());
        assert!(collect_reply(deadline, || true, || Err(()), &sent, &received).is_err());
    }

    #[::core::prelude::v1::test]
    fn pdf_reply_rejects_failed_exit_and_disconnected_pipe() {
        let (_tx, sent) = sync_channel(1);
        let (tx, received) = sync_channel(1);
        drop(tx);
        let deadline = Instant::now() + Duration::from_secs(1);
        assert!(collect_reply(deadline, || true, || Ok(Some(false)), &sent, &received).is_err());
        assert!(collect_reply(deadline, || true, || Ok(Some(true)), &sent, &received).is_err());
    }
}
