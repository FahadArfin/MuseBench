//! Windows transport for already admitted, job-owned sources. This layer
//! accepts neither a program name nor a command line. The actor keeps the
//! image, selected workspace and launch grant alive until cleanup completes.
use super::{drain, SetNamedPipeHandleState};
use musebench_core::{
    discovery_peer::{Response, ReviewedSources},
    discovery_server::Job,
    tool_discovery::same_discovery,
};
use serde_json::Value;
use std::{
    io::{self, PipeReader, PipeWriter, Write},
    os::windows::io::AsRawHandle,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const LOST: &str = "Tool connection lost. Review the sources again.";
const LIMIT: usize = 2 * 1024 * 1024 + 1;
type Checked<T> = Result<T, &'static str>;

pub(super) struct SourcePipe<'a> {
    id: String,
    input: PipeWriter,
    output: PipeReader,
    errors: PipeReader,
    remaining: usize,
    // Must close the retained Job even on protocol errors and unwinding.
    stop: Option<Box<dyn FnOnce() + 'a>>,
}
impl Drop for SourcePipe<'_> {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop()
        }
    }
}

pub(super) struct Fence<'a> {
    pub deadline: Instant,
    pub current: &'a dyn Fn() -> bool,
    pub review: &'a dyn Fn() -> Option<Value>,
}
impl Fence<'_> {
    fn check(&self) -> Checked<()> {
        if Instant::now() >= self.deadline || !(self.current)() {
            Err(LOST)
        } else {
            Ok(())
        }
    }
    fn snapshot(&self) -> Checked<Value> {
        self.check()?;
        let review = (self.review)().ok_or(LOST)?;
        self.check()?;
        musebench_core::tool_discovery::discovery_selection(&review).ok_or(LOST)
    }
}

impl<'a> SourcePipe<'a> {
    pub(super) fn new(
        id: String,
        input: PipeWriter,
        output: PipeReader,
        errors: PipeReader,
        stop: impl FnOnce() + 'a,
    ) -> Checked<Self> {
        let pipe = Self {
            id,
            input,
            output,
            errors,
            remaining: 65536,
            stop: Some(Box::new(stop)),
        };
        // PIPE_NOWAIT prevents a wedged peer from trapping the actor in WriteFile.
        if unsafe {
            SetNamedPipeHandleState(
                pipe.input.as_raw_handle(),
                &1,
                std::ptr::null(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(LOST);
        }
        Ok(pipe)
    }
    fn poll(&mut self, fence: &Fence<'_>) -> Checked<Zeroizing<Vec<u8>>> {
        fence.check()?;
        let mut errors = Zeroizing::new(Vec::new());
        let mut bytes = Zeroizing::new(Vec::new());
        drain(&mut self.errors, &mut errors, self.remaining).map_err(|_| LOST)?;
        self.remaining -= errors.len();
        if drain(&mut self.output, &mut bytes, LIMIT).map_err(|_| LOST)? {
            return Err(LOST);
        }
        Ok(bytes)
    }
    fn write(&mut self, frame: Vec<u8>, fence: &Fence<'_>) -> Checked<()> {
        let frame = Zeroizing::new(frame);
        let mut offset = 0;
        while offset < frame.len() {
            // Reject pre-sent responses, list changes and partial frames at a
            // dispatch boundary. No cached catalog is safe to use after those.
            if !self.poll(fence)?.is_empty() {
                return Err(LOST);
            }
            fence.check()?;
            match self.input.write(&frame[offset..]) {
                Ok(0) => pause(),
                Ok(n) => offset += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => pause(),
                _ => return Err(LOST),
            }
        }
        Ok(())
    }
    fn read<T>(
        &mut self,
        fence: &Fence<'_>,
        mut receive: impl FnMut(&mut &[u8]) -> Checked<Option<T>>,
    ) -> Checked<T> {
        let mut remaining = LIMIT;
        loop {
            let bytes = self.poll(fence)?;
            if bytes.is_empty() {
                pause();
                continue;
            }
            remaining = remaining.checked_sub(bytes.len()).ok_or(LOST)?;
            let mut input = bytes.as_slice();
            while !input.is_empty() {
                fence.check()?;
                if let Some(result) = receive(&mut input)? {
                    if !input.is_empty() {
                        return Err(LOST);
                    }
                    return Ok(result);
                }
            }
        }
    }
}
fn pause() {
    std::thread::sleep(Duration::from_millis(2))
}

pub(super) struct Connection<'a> {
    peers: ReviewedSources,
    pipes: Vec<SourcePipe<'a>>,
}
impl<'a> Connection<'a> {
    pub(super) fn connect(
        mut peers: ReviewedSources,
        pipes: Vec<SourcePipe<'a>>,
        fence: &Fence<'_>,
    ) -> Checked<Self> {
        let frames = peers.initialize(&fence.snapshot()?)?;
        if frames.len() != pipes.len() || frames.iter().zip(&pipes).any(|((id, _), p)| id != &p.id)
        {
            return Err(LOST);
        }
        let mut owner = Self { peers, pipes };
        for (id, frame) in frames {
            owner.request(&id, frame, true, fence)?
        }
        Ok(owner)
    }

    fn request(&mut self, id: &str, frame: Vec<u8>, init: bool, fence: &Fence<'_>) -> Checked<()> {
        let pipe = self.pipes.iter_mut().find(|p| p.id == id).ok_or(LOST)?;
        pipe.write(frame, fence)?;
        let reply = pipe.read(fence, |data| match self.peers.feed(id, data)? {
            Some(Response::Ignored) | None => Ok(None),
            Some(Response::Initialized(bytes)) if init => Ok(Some(Some(bytes))),
            Some(Response::Catalog) if !init => Ok(Some(None)),
            _ => Err(LOST),
        })?;
        if let Some(frame) = reply {
            pipe.write(frame, fence)?;
        }
        Ok(())
    }

    fn close(&mut self) {
        self.peers.close();
        self.pipes.clear();
    }

    pub(super) fn run(
        &mut self,
        job: &Job,
        fence: &Fence<'_>,
        approve: impl FnOnce(&str, &Value) -> bool,
    ) -> Checked<Value> {
        let result = self.dispatch(job, fence, approve);
        if result.is_err() || result.as_ref().is_ok_and(|v| v["outcome"] == "unknown") {
            self.close()
        }
        result
    }

    fn dispatch(
        &mut self,
        job: &Job,
        fence: &Fence<'_>,
        approve: impl FnOnce(&str, &Value) -> bool,
    ) -> Checked<Value> {
        let now = fence.snapshot()?;
        if job.search {
            for (id, frame) in self.peers.begin_search(&now, &job.args)? {
                self.request(&id, frame, false, fence)?;
            }
            return self.peers.finish_search(&fence.snapshot()?);
        }
        let (id, frame) = self.peers.refresh_for_call(&now, &job.args)?;
        self.request(&id, frame, false, fence)?;
        let pipe = self.pipes.iter_mut().find(|p| p.id == id).ok_or(LOST)?;
        let mut exchange = self
            .peers
            .approve_once(&fence.snapshot()?, |source, params| {
                approve(source, params)
                    && fence
                        .snapshot()
                        .is_ok_and(|fresh| same_discovery(&now, &fresh))
                    && pipe.poll(fence).is_ok_and(|data| data.is_empty())
            })?;
        let frame = exchange.take_frame().ok_or(LOST)?;
        // From here on even a partial write has an ambiguous outcome.
        match pipe
            .write(frame, fence)
            .and_then(|_| pipe.read(fence, |data| exchange.push(data)))
        {
            Ok(value) => Ok(value),
            Err(_) => exchange.unknown(),
        }
    }
}

// Run a single fresh listing through the same Job, image and pipe checks as
// native CLI probes. The profile owns the executable lease through shutdown.
// No tool, command line or environment is accepted from an MCP message.
pub(crate) fn list_reviewed_source(
    image: &std::fs::File,
    program: &std::path::Path,
    cwd: &std::path::Path,
    home: &crate::ordinary_profile::CliEnvironment,
    args: &crate::ordinary_profile::DiscoveryStartup,
    deadline: Instant,
    current: impl Fn() -> bool,
    definition: &Value,
    search: &Value,
    call: Option<&Job>,
) -> Result<Value, super::ProcessError> {
    use super::{Probe, ProcessError};
    use serde_json::json;
    let denied = || ProcessError::Rejected;
    let id = definition["id"].as_str().ok_or_else(denied)?;
    let selection =
        json!({"reviewed":true,"sources":[{"id":id,"revision":definition["revision"]}]});
    let reviewed =
        ReviewedSources::new(&selection, std::slice::from_ref(definition)).map_err(|_| denied())?;
    let (answer, _) = super::run_probe(
        image,
        program,
        home,
        cwd,
        deadline,
        &current,
        Probe::DiscoveryList(args),
        |io| {
            let input = io.pipes.input.take().ok_or_else(denied)?;
            let stdout = io.pipes.stdout.try_clone().map_err(|_| denied())?;
            let stderr = io.pipes.stderr.try_clone().map_err(|_| denied())?;
            let pipe = SourcePipe::new(id.to_owned(), input, stdout, stderr, || {})
                .map_err(|_| denied())?;
            // The outer supervisor closes input, waits for an empty job and
            // terminates the whole tree on any error, including missed EOF.
            let fence = Fence {
                current: &current,
                deadline,
                review: &|| Some(selection.clone()),
            };
            let mut owner =
                Connection::connect(reviewed, vec![pipe], &fence).map_err(|_| denied())?;
            let mut result = owner
                .run(
                    &Job {
                        token: 1,
                        search: true,
                        args: search.clone(),
                    },
                    &fence,
                    |_, _| false,
                )
                .map_err(|_| denied())?;
            if let Some(job) = call {
                // Re-establish the same reviewed catalog in the new process.
                // A second tools/list inside run must still match immediately
                // before writing the one approved tools/call frame.
                let row = &result["sources"][0];
                if job.search
                    || row["sourceId"] != job.args["sourceId"]
                    || row["catalogRevision"] != job.args["catalogRevision"]
                    || !row["tools"]
                        .as_array()
                        .is_some_and(|tools| tools.iter().any(|t| t["name"] == job.args["tool"]))
                {
                    return Err(denied());
                }
                result = owner
                    .run(job, &fence, |source, params| {
                        source == id
                            && params["name"] == job.args["tool"]
                            && params["arguments"] == job.args["arguments"]
                            && current()
                    })
                    .map_err(|_| denied())?;
            }
            owner.close();
            io.stage = 5;
            Ok(result)
        },
    )?;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::discovery_server::{Event, Session};
    use serde_json::json;
    use std::cell::Cell;
    use std::io::{BufRead, BufReader};
    #[test]
    fn discovery_session_round_trip_over_windows_pipes() {
        let (reader, writer) = io::pipe().unwrap();
        let (stdout, mut output) = io::pipe().unwrap();
        let (stderr, errors) = io::pipe().unwrap();
        let stopped = Cell::new(false);
        let id = "global:demo";
        let pipe =
            SourcePipe::new(id.into(), writer, stdout, stderr, || stopped.set(true)).unwrap();
        let child = std::thread::spawn(move || {
            let _held = errors;
            let mut calls = 0;
            for line in BufReader::new(reader).lines() {
                let r: Value = serde_json::from_str(&line.unwrap()).unwrap();
                let result = match r["method"].as_str().unwrap() {
                    "initialize" => {
                        json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                    }
                    "notifications/initialized" => continue,
                    "tools/list" => {
                        json!({"tools":[{"name":"hello","inputSchema":{"type":"object","properties":{}}}]})
                    }
                    "tools/call" => {
                        calls += 1;
                        assert_eq!(r["params"]["name"], "hello");
                        if calls == 2 {
                            break;
                        }
                        json!({"content":[{"type":"text","text":"welcome"}]})
                    }
                    _ => panic!("unexpected method"),
                };
                writeln!(
                    output,
                    "{}",
                    json!({"jsonrpc":"2.0","id":r["id"],"result":result})
                )
                .unwrap();
            }
            calls
        });
        let rev = "b".repeat(64);
        let selection = json!({"reviewed":true,"sources":[{"id":id,"revision":rev}]});
        let defs = [json!({"id":id,"revision":rev,"name":"demo","disabledTools":[]})];
        let fence = Fence {
            deadline: Instant::now() + Duration::from_secs(6),
            current: &|| true,
            review: &|| Some(selection.clone()),
        };
        let mut owner = Connection::connect(
            ReviewedSources::new(&selection, &defs).unwrap(),
            vec![pipe],
            &fence,
        )
        .unwrap();
        let mut client = Session::new();
        assert!(matches!(client.receive(br#"{"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":"2025-11-25"}}"#),Event::Reply(_)));
        let mut send = |n: u32, name: &str, args: Value| {
            let req = json!({"jsonrpc":"2.0","id":n,"method":"tools/call","params":{"name":name,"arguments":args}});
            let Event::Run(job) = client.receive(&serde_json::to_vec(&req).unwrap()) else {
                panic!("request rejected")
            };
            let result = owner.run(&job, &fence, |source, params| {
                source == id && params["name"] == "hello"
            });
            let Event::Reply(bytes) = client.complete(job.token, result) else {
                panic!("reply missing")
            };
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            serde_json::from_str::<Value>(frame["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap()
        };
        let catalog = send(2, "discovery_search", json!({"query":"hello"}));
        let args = json!({"sourceId":id,"catalogRevision":catalog["sources"][0]["catalogRevision"],"tool":"hello","arguments":{}});
        assert_eq!(
            send(3, "discovery_call", args.clone())["result"]["content"][0]["text"],
            "welcome"
        );
        assert_eq!(send(4, "discovery_call", args)["outcome"], "unknown");
        assert!(stopped.get());
        assert_eq!(child.join().unwrap(), 2);
    }
}
