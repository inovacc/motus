//! The control pipe: one engine per machine. `motus run` serves it as an extension of its own
//! process; `motus mcp stdio` is its client and forwards every tool call to the engine that is
//! up, so the same scheduler, emergency stop, rate limit and record apply to every caller.
//!
//! The protocol is JSON lines, one request and one reply per line, each at most 64 MiB, and
//! `"v": 1` in the first line of each side. Requests: `{"id": n, "op": "tools"}` and `{"id": n,
//! "op": "call", "tool": "...", "arguments": {...}, "client": "..."?}`, where the optional
//! `client` is the name the MCP client declared (the server cleans it; an older client sends
//! none, and the call is the same without it). Replies: `{"id": n, "ok": ...}` or
//! `{"id": n, "error": "..."}`; a call's `ok` is `{"report": {...}, "is_error": bool,
//! "png_base64": "..."?}`. An unknown operation is an error reply, not a dropped connection:
//! later deliverables add operations. `{"id": n, "op": "quit"}` is answered `{"quitting": true}` and then
//! stops this Motus as Quit in its tray menu does (motus restart); an older Motus refuses it. `{"id": n, "op":
//! "version"}` is answered `{"version": "a.b.c"}`; a Motus older than 0.3.5 refuses it. Requests on one connection may overlap: each call runs as
//! its own task and its reply carries the id.
//!
//! Only the same Windows user is served, and only the same user is served *by*: each end checks
//! the process at the other end before a byte of a tool call (which may be typed text) is
//! written or read. Nothing typed and no pixel goes to a log from here: errors name the
//! operation and the tool, never the arguments.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use motus::{BoxFuture, EngineHandle, Extension, ExtensionError, Stop, ToolInfo, ToolOutcome};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::{Mutex, Semaphore};
use win32::pipe::Side;

/// The protocol version both sides send in their first line.
pub const VERSION: u32 = 1;
/// The longest line either side reads or writes.
pub const MAX_LINE: usize = 64 * 1024 * 1024;
/// How many connections the server serves at once; more are dropped.
pub const MAX_CONNECTIONS: usize = 16;
/// How long a connection may take to send its first line before it is closed.
pub const FIRST_LINE_TIMEOUT: Duration = Duration::from_secs(10);
/// How many calls one connection may have in progress; a further one is answered `busy`.
pub const MAX_IN_FLIGHT: usize = 8;
/// Windows' "all pipe instances are busy".
const ERROR_PIPE_BUSY: i32 = 231;

// --- the line codec ---------------------------------------------------------------------

enum Line {
    End,
    Text(Vec<u8>),
    TooLong,
}

/// Reads one line of at most `max` bytes. A longer one is `TooLong` and the rest of it is not
/// read: the caller closes the connection.
async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R, max: usize) -> io::Result<Line> {
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return Ok(if line.is_empty() {
                Line::End
            } else {
                Line::Text(line)
            });
        }
        match buf.iter().position(|b| *b == b'\n') {
            Some(at) => {
                let fits = line.len() + at <= max;
                if fits {
                    line.extend_from_slice(&buf[..at]);
                }
                reader.consume(at + 1);
                return Ok(if fits {
                    Line::Text(line)
                } else {
                    Line::TooLong
                });
            }
            None => {
                let n = buf.len();
                if line.len() + n > max {
                    return Ok(Line::TooLong);
                }
                line.extend_from_slice(buf);
                reader.consume(n);
            }
        }
    }
}

/// Writes `value` as one line. A line longer than `max` is `InvalidData` and nothing is written.
async fn write_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &Value,
    max: usize,
) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a line is longer than the protocol allows",
        ));
    }
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await
}

// --- the server side ---------------------------------------------------------------------

/// What the server needs of an engine: the engine handle in the program, a fake in the tests.
pub trait Engine: Send + Sync + 'static {
    fn tools(&self) -> Vec<ToolInfo>;
    /// Runs `tool` for the local session `session`, whose client declared the name `client`
    /// (already cleaned), if it did.
    fn call(
        &self,
        tool: &str,
        arguments: Value,
        session: String,
        client: Option<String>,
    ) -> BoxFuture<'static, ToolOutcome>;
}

impl Engine for EngineHandle {
    fn tools(&self) -> Vec<ToolInfo> {
        EngineHandle::tools(self)
    }

    fn call(
        &self,
        tool: &str,
        arguments: Value,
        session: String,
        client: Option<String>,
    ) -> BoxFuture<'static, ToolOutcome> {
        let handle = self.clone();
        let tool = tool.to_owned();
        Box::pin(async move {
            handle
                .call(&tool, arguments, motus::Caller::Local { session, client })
                .await
        })
    }
}

/// The client name a `call` request carries, cleaned: the line is the other end's, and the name
/// is shown to the person. Absent, not a string, or empty once cleaned: none.
fn client_of(request: &Value) -> Option<String> {
    request
        .get("client")
        .and_then(Value::as_str)
        .and_then(motus::clean_client_name)
}

/// The write half of a connection, and whether the next line is its first (it carries `v`).
struct Out<W> {
    writer: W,
    first: bool,
}

/// Sends one reply. The first one of a connection carries `"v": 1`. A reply too large for a line
/// is replaced by an error reply with the same id.
async fn send<W: AsyncWrite + Unpin>(
    out: &Mutex<Out<W>>,
    mut reply: Value,
    max: usize,
) -> io::Result<()> {
    let mut out = out.lock().await;
    if out.first {
        reply["v"] = json!(VERSION);
    }
    let written = match write_line(&mut out.writer, &reply, max).await {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            let mut small = json!({
                "id": reply["id"],
                "error": "the reply is larger than a control line may be",
            });
            if out.first {
                small["v"] = json!(VERSION);
            }
            write_line(&mut out.writer, &small, max).await
        }
        other => other,
    };
    out.first = false;
    written
}

fn tools_ok(tools: &[ToolInfo]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "schema": t.schema,
                    "peer": t.peer,
                })
            })
            .collect(),
    )
}

fn call_ok(outcome: &ToolOutcome) -> Value {
    let mut ok = json!({ "report": outcome.report, "is_error": outcome.is_error });
    if let Some(png) = &outcome.png {
        ok["png_base64"] = json!(base64::engine::general_purpose::STANDARD.encode(png));
    }
    ok
}

/// Serves one connection until the client closes it, a line is too long, or `stop`. `session` is
/// the caller's name in the engine (`stdio:<pid>`), decided by the server, never by a message.
pub async fn serve_connection<S>(
    stream: S,
    session: String,
    engine: Arc<dyn Engine>,
    stop: Stop,
    max: usize,
    first_line: Duration,
) where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let (read, write) = tokio::io::split(stream);
    // A connection that says nothing for `first_line` is closed: it holds one of the sixteen.
    let deadline = tokio::time::Instant::now() + first_line;
    let room = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
    let mut reader = BufReader::new(read);
    let out = Arc::new(Mutex::new(Out {
        writer: write,
        first: true,
    }));
    // Dropped with the connection: a call still running for a client that went away is ended.
    let mut calls = tokio::task::JoinSet::new();
    let mut first = true;
    loop {
        while calls.try_join_next().is_some() {}
        let line = tokio::select! {
            line = async {
                if first {
                    tokio::time::timeout_at(deadline, read_line(&mut reader, max))
                        .await
                        .unwrap_or(Ok(Line::End))
                } else {
                    read_line(&mut reader, max).await
                }
            } => line,
            () = stop.stopped() => break,
        };
        let bytes = match line {
            Ok(Line::Text(bytes)) => bytes,
            Ok(Line::End) | Err(_) => break,
            Ok(Line::TooLong) => {
                let _ = send(
                    &out,
                    json!({ "id": null, "error": "request too long" }),
                    max,
                )
                .await;
                break;
            }
        };
        let Ok(request) = serde_json::from_slice::<Value>(&bytes) else {
            let _ = send(
                &out,
                json!({ "id": null, "error": "the line is not JSON" }),
                max,
            )
            .await;
            continue;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        if std::mem::take(&mut first) && request.get("v") != Some(&json!(VERSION)) {
            let reply = json!({ "id": id, "error": "the first line must say \"v\": 1" });
            let _ = send(&out, reply, max).await;
            break;
        }
        match request.get("op").and_then(Value::as_str) {
            Some("tools") => {
                let reply = json!({ "id": id, "ok": tools_ok(&engine.tools()) });
                let _ = send(&out, reply, max).await;
            }
            Some("call") => {
                let Some(tool) = request.get("tool").and_then(Value::as_str) else {
                    let reply = json!({ "id": id, "error": "a call needs a tool" });
                    let _ = send(&out, reply, max).await;
                    continue;
                };
                let arguments = request.get("arguments").cloned().unwrap_or(Value::Null);
                // At most MAX_IN_FLIGHT calls run at once on a connection; one more is answered
                // at once, not queued, and the connection stays.
                let Ok(permit) = Arc::clone(&room).try_acquire_owned() else {
                    let reply = json!({ "id": id, "error": "busy" });
                    let _ = send(&out, reply, max).await;
                    continue;
                };
                let running = engine.call(tool, arguments, session.clone(), client_of(&request));
                let out = Arc::clone(&out);
                calls.spawn(async move {
                    let outcome = running.await;
                    let _ = send(&out, json!({ "id": id, "ok": call_ok(&outcome) }), max).await;
                    drop(permit);
                });
            }
            Some("version") => {
                // The version of this Motus, so a newer program can tell it is running an old one.
                let reply = json!({ "id": id, "ok": { "version": env!("CARGO_PKG_VERSION") } });
                let _ = send(&out, reply, max).await;
            }
            Some("quit") => {
                // As Quit in the tray menu: the same stop, once the answer is written. A newer
                // program asks it to make room for itself (motus restart).
                let _ = send(&out, json!({ "id": id, "ok": { "quitting": true } }), max).await;
                stop.stop();
                break;
            }
            _ => {
                let reply = json!({ "id": id, "error": "unknown operation" });
                let _ = send(&out, reply, max).await;
            }
        }
    }
}

/// `motus run`'s side: serves the pipe `name` until `stop`.
pub struct Control {
    name: String,
}

impl Control {
    pub fn new(name: String) -> Self {
        Self { name }
    }
}

impl Extension for Control {
    fn start(
        self: Box<Self>,
        engine: EngineHandle,
        stop: Stop,
    ) -> BoxFuture<'static, Result<(), ExtensionError>> {
        Box::pin(async move { serve(&self.name, Arc::new(engine), stop).await })
    }
}

fn instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    ServerOptions::new()
        .first_pipe_instance(first)
        .reject_remote_clients(true)
        .create(name)
}

/// Accepts connections on the pipe `name`: the next instance is created before the connected one
/// is handed off, so there is always one to connect to. A client that is not this user is dropped
/// before a byte is read.
pub async fn serve(name: &str, engine: Arc<dyn Engine>, stop: Stop) -> Result<(), ExtensionError> {
    let mut listening =
        instance(name, true).map_err(|e| format!("control pipe {name} cannot be created: {e}"))?;
    let room = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        tokio::select! {
            connected = listening.connect() => {
                connected.map_err(|e| format!("control pipe {name}: {e}"))?;
            }
            () = stop.stopped() => return Ok(()),
        }
        let connected = std::mem::replace(
            &mut listening,
            instance(name, false).map_err(|e| format!("control pipe {name}: {e}"))?,
        );
        let raw = connected.as_raw_handle();
        let session = match win32::pipe::trusted_peer(raw, Side::Client) {
            Ok(true) => match win32::pipe::process_id(raw, Side::Client) {
                Ok(pid) => format!("stdio:{pid}"),
                Err(_) => continue,
            },
            // Another user, or one that cannot be told: refused (fail closed).
            Ok(false) | Err(_) => continue,
        };
        let Ok(permit) = Arc::clone(&room).try_acquire_owned() else {
            continue;
        };
        let engine = Arc::clone(&engine);
        let stop = stop.clone();
        tokio::spawn(async move {
            serve_connection(
                connected,
                session,
                engine,
                stop,
                MAX_LINE,
                FIRST_LINE_TIMEOUT,
            )
            .await;
            drop(permit);
        });
    }
}

// --- the client side ---------------------------------------------------------------------

/// One request and its reply over `stream`. The reply must carry `"v": 1` and the request's id;
/// an `error` reply is an `Err` with the server's words.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    mut request: Value,
    max: usize,
) -> Result<Value, String> {
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    request["v"] = json!(VERSION);
    write_line(&mut write, &request, max)
        .await
        .map_err(|e| format!("could not send the request: {e}"))?;
    let reply: Value = match read_line(&mut reader, max).await {
        Ok(Line::Text(bytes)) => {
            serde_json::from_slice(&bytes).map_err(|_| "the reply is not JSON".to_owned())?
        }
        Ok(Line::End) => return Err("the running Motus closed the connection".into()),
        Ok(Line::TooLong) => return Err("the reply is longer than a control line may be".into()),
        Err(e) => return Err(format!("could not read the reply: {e}")),
    };
    if reply.get("v") != Some(&json!(VERSION)) {
        return Err("the other end does not speak control protocol 1".into());
    }
    if reply.get("id") != request.get("id") {
        return Err("the reply is for another request".into());
    }
    if reply.get("error").is_some() {
        // The words come from the other end of the pipe: they are not carried anywhere a log
        // could reach.
        return Err("the running Motus refused the request".into());
    }
    reply
        .get("ok")
        .cloned()
        .ok_or_else(|| "the reply has neither ok nor error".to_owned())
}

fn parse_tools(ok: &Value) -> Result<Vec<ToolInfo>, String> {
    let rows = ok.as_array().ok_or("the tool list is not a list")?;
    rows.iter()
        .map(|row| {
            Ok(ToolInfo {
                name: row["name"].as_str().ok_or("a tool has no name")?.to_owned(),
                description: row["description"].as_str().unwrap_or_default().to_owned(),
                schema: row["schema"].clone(),
                peer: row["peer"].as_bool().unwrap_or(false),
            })
        })
        .collect::<Result<_, &str>>()
        .map_err(str::to_owned)
}

fn parse_call(ok: &Value) -> Result<ToolOutcome, String> {
    let png = match ok.get("png_base64").and_then(Value::as_str) {
        Some(text) => Some(
            base64::engine::general_purpose::STANDARD
                .decode(text)
                .map_err(|_| "the image in the reply is not base64".to_owned())?,
        ),
        None => None,
    };
    Ok(ToolOutcome {
        report: ok.get("report").cloned().ok_or("the call has no report")?,
        png,
        response_text: None,
        is_error: ok.get("is_error").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Opens the pipe and checks, before anything is written, that the process serving it is this
/// user's.
async fn connect(name: &str) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, String> {
    for _ in 0..40 {
        match ClientOptions::new().open(name) {
            Ok(client) => {
                return match win32::pipe::trusted_peer(client.as_raw_handle(), Side::Server) {
                    Ok(true) => Ok(client),
                    Ok(false) => Err(
                        "the control pipe is served by another user or by a process of lower integrity"
                            .into(),
                    ),
                    Err(e) => Err(format!("could not tell who serves the control pipe: {e}")),
                };
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(format!("could not open the control pipe: {e}")),
        }
    }
    Err("the control pipe stayed busy".into())
}

/// The tools of the running Motus, reached over its control pipe: one connection per request,
/// so a Motus that was restarted is found again by the next call.
pub struct PipeForward {
    name: String,
}

impl PipeForward {
    pub fn new(name: String) -> Self {
        Self { name }
    }

    async fn ask(&self, request: Value) -> Result<Value, String> {
        let client = connect(&self.name).await?;
        exchange(client, request, MAX_LINE).await
    }
}

impl motus::Forward for PipeForward {
    fn version(&self) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            match self.ask(json!({ "id": 1, "op": "version" })).await {
                Ok(ok) => Ok(ok["version"].as_str().map(str::to_owned)),
                // A Motus older than the operation refuses it: it does not tell.
                Err(e) if e.contains("refused the request") => Ok(None),
                Err(e) => Err(format!("version: {e}")),
            }
        })
    }

    fn tools(&self) -> BoxFuture<'_, Result<Vec<ToolInfo>, String>> {
        Box::pin(async move {
            let ok = self
                .ask(json!({ "id": 1, "op": "tools" }))
                .await
                .map_err(|e| format!("tools: {e}"))?;
            parse_tools(&ok).map_err(|e| format!("tools: {e}"))
        })
    }

    fn call(
        &self,
        tool: &str,
        arguments: Value,
        client: Option<String>,
    ) -> BoxFuture<'_, Result<ToolOutcome, String>> {
        let tool = tool.to_owned();
        Box::pin(async move {
            let mut request =
                json!({ "id": 1, "op": "call", "tool": tool, "arguments": arguments });
            if let Some(client) = client {
                request["client"] = json!(client);
            }
            let ok = self
                .ask(request)
                .await
                .map_err(|e| format!("call {tool}: {e}"))?;
            parse_call(&ok).map_err(|e| format!("call {tool}: {e}"))
        })
    }
}

/// How long `motus restart` waits for the running Motus to let go of the pipe.
pub const QUIT_WAIT: Duration = Duration::from_secs(20);

/// Asks the Motus serving `name` to quit, as Quit in its tray menu does. `Ok(false)`: it is older
/// than the operation and does not quit on request.
pub async fn ask_quit(name: &str) -> Result<bool, String> {
    let client = connect(name).await?;
    match exchange(client, json!({ "id": 1, "op": "quit" }), MAX_LINE).await {
        Ok(_) => Ok(true),
        // A Motus older than the operation answers that it refuses it.
        Err(e) if e.contains("refused the request") => Ok(false),
        Err(e) => Err(e),
    }
}

/// What `motus mcp stdio` finds when it looks for a running Motus.
#[derive(Debug, PartialEq, Eq)]
pub enum Probe {
    /// No pipe of that name: no Motus is running.
    Absent,
    /// A pipe served by this user.
    Ours,
    /// A pipe that exists and is not this user's or is served at a lower integrity level, or
    /// whose server cannot be told apart. The
    /// caller refuses to go on.
    Foreign(String),
}

/// Looks for the pipe `name` without waiting on it, and checks who serves it.
pub fn probe(name: &str) -> Probe {
    for _ in 0..20 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
        {
            Ok(file) => {
                return match win32::pipe::trusted_peer(file.as_raw_handle(), Side::Server) {
                    Ok(true) => Probe::Ours,
                    Ok(false) => Probe::Foreign(
                        "served by another user or by a process of lower integrity".into(),
                    ),
                    Err(e) => Probe::Foreign(e.to_string()),
                };
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Probe::Absent,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Probe::Foreign(e.to_string()),
        }
    }
    Probe::Foreign("every instance of the pipe stayed busy".into())
}

/// How long `motus mcp stdio` waits for the Motus it started to serve the pipe.
pub const HOST_START: Duration = Duration::from_secs(20);
/// How often it looks while it waits.
const HOST_LOOK_EVERY: Duration = Duration::from_millis(100);

/// Starts `motus run` on its own, with its icon in the notification area: no console, none of
/// this process's handles (stdout here carries the protocol), and out of this process's job when
/// the job allows it, so the Motus outlives the client that started this process. Windows
/// refuses `CREATE_BREAKAWAY_FROM_JOB` with "access denied" when the job does not allow breaking
/// away; it is then started inside the job.
pub fn start_host() -> io::Result<u32> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    let exe = std::env::current_exe()?;
    // Windows starts the program with every inheritable handle of this process. This process's
    // own standard handles are the client's pipes: a Motus holding them would keep the client's
    // pipes open after this process ends. None of them is passed on (a console's handles may
    // refuse the change; they are not pipes).
    let _ = win32::handle::not_inherited(&std::io::stdin());
    let _ = win32::handle::not_inherited(&std::io::stdout());
    let _ = win32::handle::not_inherited(&std::io::stderr());
    let spawn = |flags: u32| {
        Command::new(&exe)
            .arg("run")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
            .map(|child| child.id())
    };
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match spawn(flags | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => spawn(flags),
        started => started,
    }
}

/// Looks with `look` until a Motus of this user serves the pipe, a foreign one is found, or
/// `tries` looks have been made, pausing `pause` between them. Returns the last look.
pub fn wait_until_served(mut look: impl FnMut() -> Probe, tries: u32, pause: Duration) -> Probe {
    let mut seen = look();
    for _ in 1..tries {
        if seen != Probe::Absent {
            break;
        }
        std::thread::sleep(pause);
        seen = look();
    }
    seen
}

/// Starts a Motus in the notification area, waits for it to serve the pipe `name`, and gives the
/// process id it was started with. A Motus started at the same moment by another client may be
/// the one that serves: the second one finds the pipe taken and ends.
pub fn start_host_and_wait(name: &str) -> Result<u32, String> {
    let pid = start_host().map_err(|e| format!("could not start it: {e}"))?;
    let tries =
        u32::try_from(HOST_START.as_millis() / HOST_LOOK_EVERY.as_millis()).unwrap_or(u32::MAX);
    match wait_until_served(|| probe(name), tries, HOST_LOOK_EVERY) {
        Probe::Ours => Ok(pid),
        Probe::Absent => Err(format!(
            "it did not serve the control pipe within {} s",
            HOST_START.as_secs()
        )),
        Probe::Foreign(why) => Err(format!("the control pipe is not this user's ({why})")),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use motus::Forward;
    use tokio::io::DuplexStream;
    use tokio::sync::Notify;

    use super::*;

    /// An engine with made-up answers: no desktop, no hooks.
    struct Fake {
        gate: Arc<Notify>,
    }

    impl Fake {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                gate: Arc::new(Notify::new()),
            })
        }
    }

    impl Engine for Fake {
        fn tools(&self) -> Vec<ToolInfo> {
            vec![ToolInfo {
                name: "status".into(),
                description: "the state".into(),
                schema: json!({ "type": "object" }),
                peer: true,
            }]
        }

        fn call(
            &self,
            tool: &str,
            arguments: Value,
            session: String,
            client: Option<String>,
        ) -> BoxFuture<'static, ToolOutcome> {
            let tool = tool.to_owned();
            let gate = Arc::clone(&self.gate);
            Box::pin(async move {
                match tool.as_str() {
                    "slow" => gate.notified().await,
                    "fast" => gate.notify_one(),
                    _ => {}
                }
                ToolOutcome {
                    report: json!({ "tool": tool, "session": session, "client": client, "arguments": arguments }),
                    png: (tool == "shot").then(|| vec![0, 1, 2, 255]),
                    response_text: None,
                    is_error: tool == "refused",
                }
            })
        }
    }

    fn pair() -> (DuplexStream, DuplexStream) {
        tokio::io::duplex(1 << 20)
    }

    fn serve_on(end: DuplexStream, max: usize) {
        serve_on_within(end, max, FIRST_LINE_TIMEOUT);
    }

    fn serve_on_within(end: DuplexStream, max: usize, first_line: Duration) {
        tokio::spawn(serve_connection(
            end,
            "stdio:4242".into(),
            Fake::new(),
            Stop::new(),
            max,
            first_line,
        ));
    }

    #[tokio::test]
    async fn a_connection_that_sends_no_first_line_in_time_is_closed() {
        let (client, server) = pair();
        serve_on_within(server, MAX_LINE, Duration::from_millis(100));
        let (mut reader, _write) = lines_of(client).await;
        // The client keeps its end open and says nothing: the server closes its side.
        assert_eq!(next(&mut reader).await, Value::Null);
    }

    #[tokio::test]
    async fn a_ninth_call_in_progress_is_answered_busy_and_the_connection_stays() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let (mut reader, mut write) = lines_of(client).await;
        for id in 1..=MAX_IN_FLIGHT {
            let line = format!(
                "{{\"v\":1,\"id\":{id},\"op\":\"call\",\"tool\":\"slow\",\"arguments\":{{}}}}\n"
            );
            write.write_all(line.as_bytes()).await.expect("write");
        }
        write
            .write_all(b"{\"id\":99,\"op\":\"call\",\"tool\":\"slow\",\"arguments\":{}}\n")
            .await
            .expect("write");
        let busy = next(&mut reader).await;
        assert_eq!(busy["id"], 99);
        assert_eq!(busy["error"], "busy");
        write
            .write_all(b"{\"id\":100,\"op\":\"tools\"}\n")
            .await
            .expect("write");
        let again = next(&mut reader).await;
        assert_eq!(again["id"], 100);
        assert!(again.get("ok").is_some(), "the connection stays");
    }

    async fn lines_of(
        end: DuplexStream,
    ) -> (
        BufReader<tokio::io::ReadHalf<DuplexStream>>,
        tokio::io::WriteHalf<DuplexStream>,
    ) {
        let (read, write) = tokio::io::split(end);
        (BufReader::new(read), write)
    }

    async fn next(reader: &mut BufReader<tokio::io::ReadHalf<DuplexStream>>) -> Value {
        match tokio::time::timeout(Duration::from_secs(10), read_line(reader, MAX_LINE))
            .await
            .expect("answered in time")
            .expect("read")
        {
            Line::Text(bytes) => serde_json::from_slice(&bytes).expect("json"),
            Line::End => Value::Null,
            Line::TooLong => panic!("too long"),
        }
    }

    /// The `client` the fake engine saw for a `call` request carrying `extra` beside its tool.
    async fn client_seen(extra: Value) -> Value {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let mut request = json!({ "id": 3, "op": "call", "tool": "status", "arguments": {} });
        if let Value::Object(fields) = extra {
            for (key, value) in fields {
                request[key] = value;
            }
        }
        let reply = exchange(client, request, MAX_LINE).await.expect("a reply");
        parse_call(&reply).expect("outcome").report["client"].clone()
    }

    #[tokio::test]
    async fn a_calls_client_name_reaches_the_engine_cleaned_and_an_old_client_sends_none() {
        assert_eq!(
            client_seen(json!({ "client": "  Claude\u{7} Code\n" })).await,
            json!("Claude Code")
        );
        assert_eq!(client_seen(json!({})).await, Value::Null, "none sent");
        assert_eq!(client_seen(json!({ "client": 5 })).await, Value::Null);
        assert_eq!(
            client_seen(json!({ "client": "\u{7} \n" })).await,
            Value::Null
        );
        assert_eq!(
            client_seen(json!({ "client": "z".repeat(300) })).await,
            json!("z".repeat(48))
        );
    }

    #[tokio::test]
    async fn a_calls_client_name_is_not_taken_from_the_arguments_or_the_session() {
        // The session is the server's, from the pipe; only the request's own `client` counts.
        assert_eq!(
            client_seen(json!({ "arguments": { "client": "from-arguments" } })).await,
            Value::Null
        );
    }

    #[tokio::test]
    async fn a_call_with_an_image_and_one_without_round_trip() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let with = exchange(
            client,
            json!({ "id": 7, "op": "call", "tool": "shot", "arguments": { "x": 1 } }),
            MAX_LINE,
        )
        .await
        .expect("a reply");
        assert!(with.get("png_base64").is_some());
        let outcome = parse_call(&with).expect("outcome");
        assert_eq!(outcome.png, Some(vec![0, 1, 2, 255]));
        assert!(!outcome.is_error);
        assert_eq!(outcome.report["arguments"], json!({ "x": 1 }));
        assert_eq!(
            outcome.report["session"], "stdio:4242",
            "the session is the server's, from the pipe"
        );

        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let without = exchange(
            client,
            json!({ "id": 8, "op": "call", "tool": "refused", "arguments": {} }),
            MAX_LINE,
        )
        .await
        .expect("a reply");
        assert!(without.get("png_base64").is_none());
        let outcome = parse_call(&without).expect("outcome");
        assert_eq!(outcome.png, None);
        assert!(outcome.is_error);
    }

    #[tokio::test]
    async fn the_tool_list_round_trips() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let ok = exchange(client, json!({ "id": 1, "op": "tools" }), MAX_LINE)
            .await
            .expect("a reply");
        let tools = parse_tools(&ok).expect("tools");
        assert_eq!(tools, Fake::new().tools());
    }

    #[tokio::test]
    async fn an_oversized_request_is_refused_and_the_connection_closed() {
        let (client, server) = pair();
        serve_on(server, 64);
        let (mut reader, mut write) = lines_of(client).await;
        let long = format!(
            "{{\"v\":1,\"id\":1,\"op\":\"call\",\"tool\":\"{}\"}}\n",
            "x".repeat(200)
        );
        write.write_all(long.as_bytes()).await.expect("write");
        let reply = next(&mut reader).await;
        assert_eq!(reply["error"], "request too long");
        assert_eq!(next(&mut reader).await, Value::Null, "then it is closed");
    }

    #[tokio::test]
    async fn a_line_at_the_limit_passes_and_one_byte_over_does_not() {
        // The limit is the same for what is read and what is written: at 100 bytes the request
        // is read, and its reply (longer) becomes the "larger" error; at 101 the request is not.
        let base = "{\"v\":1,\"id\":1,\"op\":\"tools\"}";
        let at = format!("{base}{}", " ".repeat(100 - base.len()));
        assert_eq!(at.len(), 100);
        let (client, server) = pair();
        serve_on(server, 100);
        let (mut reader, mut write) = lines_of(client).await;
        write
            .write_all(format!("{at}\n").as_bytes())
            .await
            .expect("write");
        let read = next(&mut reader).await;
        assert!(
            read["error"].as_str().is_some_and(|e| e.contains("larger")),
            "the request was read: {read}"
        );
        write
            .write_all(format!("{at} \n").as_bytes())
            .await
            .expect("write");
        assert_eq!(next(&mut reader).await["error"], "request too long");
    }

    #[tokio::test]
    async fn an_unknown_operation_is_answered_and_the_connection_stays() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let (mut reader, mut write) = lines_of(client).await;
        write
            .write_all(b"{\"v\":1,\"id\":3,\"op\":\"nope\"}\n")
            .await
            .expect("write");
        let reply = next(&mut reader).await;
        assert_eq!(reply["id"], 3);
        assert_eq!(reply["v"], 1, "the first reply carries the version");
        assert_eq!(reply["error"], "unknown operation");
        write
            .write_all(b"{\"id\":4,\"op\":\"tools\"}\n")
            .await
            .expect("write");
        let again = next(&mut reader).await;
        assert_eq!(again["id"], 4);
        assert!(again.get("ok").is_some(), "still served");
        assert!(again.get("v").is_none(), "only the first reply says v");
    }

    #[tokio::test]
    async fn a_first_line_without_the_version_is_refused_and_closed() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let (mut reader, mut write) = lines_of(client).await;
        write
            .write_all(b"{\"id\":1,\"op\":\"tools\"}\n")
            .await
            .expect("write");
        assert!(next(&mut reader).await["error"].is_string());
        assert_eq!(next(&mut reader).await, Value::Null);
    }

    #[tokio::test]
    async fn calls_on_one_connection_overlap_and_replies_carry_the_id() {
        let (client, server) = pair();
        serve_on(server, MAX_LINE);
        let (mut reader, mut write) = lines_of(client).await;
        // The slow call waits for the fast one; its reply must come second.
        write
            .write_all(b"{\"v\":1,\"id\":1,\"op\":\"call\",\"tool\":\"slow\",\"arguments\":{}}\n")
            .await
            .expect("write");
        write
            .write_all(b"{\"id\":2,\"op\":\"call\",\"tool\":\"fast\",\"arguments\":{}}\n")
            .await
            .expect("write");
        let first = next(&mut reader).await;
        let second = next(&mut reader).await;
        assert_eq!(first["id"], 2);
        assert_eq!(second["id"], 1);
        assert_eq!(second["ok"]["report"]["tool"], "slow");
    }

    #[tokio::test]
    async fn a_reply_that_is_not_for_this_request_or_not_versioned_is_refused() {
        for reply in [
            "{\"v\":1,\"id\":99,\"ok\":{}}\n",
            "{\"id\":1,\"ok\":{}}\n",
            "{\"v\":2,\"id\":1,\"ok\":{}}\n",
            "not json\n",
        ] {
            let (client, mut server) = pair();
            tokio::spawn(async move {
                let mut sink = BufReader::new(&mut server);
                let _ = read_line(&mut sink, MAX_LINE).await;
                let _ = server.write_all(reply.as_bytes()).await;
            });
            let got = exchange(client, json!({ "id": 1, "op": "tools" }), MAX_LINE).await;
            assert!(got.is_err(), "{reply}");
        }
        let (client, server) = pair();
        drop(server);
        assert!(
            exchange(client, json!({ "id": 1, "op": "tools" }), 10)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_words_of_an_error_reply_do_not_come_out_of_the_client() {
        let (client, mut server) = pair();
        tokio::spawn(async move {
            let mut sink = BufReader::new(&mut server);
            let _ = read_line(&mut sink, MAX_LINE).await;
            let _ = server
                .write_all(b"{\"v\":1,\"id\":1,\"error\":\"SERVER-MARKER-77\"}\n")
                .await;
        });
        let said = exchange(client, json!({ "id": 1, "op": "tools" }), MAX_LINE)
            .await
            .expect_err("an error reply");
        assert!(!said.contains("SERVER-MARKER-77"), "{said}");
    }

    #[tokio::test]
    async fn a_reply_too_large_for_a_line_becomes_an_error_reply() {
        let (client, server) = pair();
        // Room for the request, not for the tool's reply.
        serve_on(server, 90);
        let (mut reader, mut write) = lines_of(client).await;
        write
            .write_all(b"{\"v\":1,\"id\":5,\"op\":\"call\",\"tool\":\"shot\",\"arguments\":{}}\n")
            .await
            .expect("write");
        let reply = next(&mut reader).await;
        assert_eq!(reply["id"], 5);
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|e| e.contains("larger"))
        );
    }

    fn pipe_name(tag: &str) -> String {
        static N: AtomicU32 = AtomicU32::new(0);
        format!(
            r"\\.\pipe\motus-control-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn no_pipe_is_absent() {
        assert_eq!(probe(&pipe_name("absent")), Probe::Absent);
    }

    /// The real pipe, with a fake engine: the same user is served, the session is this
    /// process's id read from the pipe, and the probe and the forward find it.
    #[tokio::test]
    async fn the_real_pipe_serves_this_user_and_names_the_session_from_the_pipe() {
        let name = pipe_name("real");
        let stop = Stop::new();
        let server = tokio::spawn({
            let (name, stop) = (name.clone(), stop.clone());
            async move { serve(&name, Fake::new(), stop).await }
        });
        // The pipe exists once `serve` has created its first instance.
        let mut ours = Probe::Absent;
        for _ in 0..100 {
            ours = probe(&name);
            if ours != Probe::Absent {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(ours, Probe::Ours);
        let forward = PipeForward::new(name.clone());
        // The running Motus tells its version (BUG-072).
        assert_eq!(
            motus::Forward::version(&forward).await,
            Ok(Some(env!("CARGO_PKG_VERSION").to_owned()))
        );
        let tools = forward.tools().await.expect("tools");
        assert_eq!(tools[0].name, "status");
        let outcome = forward
            .call("anything", json!({ "k": "v" }), Some("Pipe Client".into()))
            .await
            .expect("a call");
        assert_eq!(
            outcome.report["session"],
            format!("stdio:{}", std::process::id())
        );
        assert_eq!(outcome.report["client"], "Pipe Client");
        let nameless = forward
            .call("anything", json!({}), None)
            .await
            .expect("a call");
        assert_eq!(nameless.report["client"], Value::Null);
        stop.stop();
        let ended = tokio::time::timeout(Duration::from_secs(10), server)
            .await
            .expect("the server ended")
            .expect("task");
        assert!(ended.is_ok());
    }

    /// `quit` over the real pipe: the answer comes back, the server stops as Quit in the tray
    /// does, and the pipe is gone, so a newer program can take the name (motus restart).
    #[tokio::test]
    async fn quit_stops_the_server_and_lets_go_of_the_pipe() {
        let name = pipe_name("quit");
        let stop = Stop::new();
        let server = tokio::spawn({
            let (name, stop) = (name.clone(), stop.clone());
            async move { serve(&name, Fake::new(), stop).await }
        });
        for _ in 0..100 {
            if probe(&name) != Probe::Absent {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(ask_quit(&name).await, Ok(true));
        let ended = tokio::time::timeout(Duration::from_secs(10), server)
            .await
            .expect("the server ended")
            .expect("task");
        assert!(ended.is_ok());
        assert!(stop.is_stopped(), "the same stop the tray's Quit uses");
        let mut gone = false;
        for _ in 0..100 {
            if probe(&name) == Probe::Absent {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(gone, "the pipe is let go of");
    }

    #[tokio::test]
    async fn a_second_server_on_the_same_name_cannot_be_created() {
        let name = pipe_name("twice");
        let stop = Stop::new();
        let first = tokio::spawn({
            let (name, stop) = (name.clone(), stop.clone());
            async move { serve(&name, Fake::new(), stop).await }
        });
        for _ in 0..100 {
            if probe(&name) != Probe::Absent {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let second = serve(&name, Fake::new(), Stop::new()).await;
        assert!(second.is_err(), "the first instance is taken");
        stop.stop();
        let _ = first.await;
    }

    #[tokio::test]
    async fn a_forward_with_no_server_says_so_and_names_the_tool_not_the_arguments() {
        let forward = PipeForward::new(pipe_name("nobody"));
        let said = forward
            .call("mouse_move", json!({ "x": 987_654 }), None)
            .await
            .expect_err("nobody serves it");
        assert!(said.contains("mouse_move"), "{said}");
        assert!(!said.contains("987654"), "{said}");
    }

    /// Hands out the looks in `seen`, then `Absent`, and counts them.
    fn looks(seen: Vec<Probe>) -> (impl FnMut() -> Probe, std::rc::Rc<std::cell::Cell<u32>>) {
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut seen = seen.into_iter();
        let counted = std::rc::Rc::clone(&count);
        (
            move || {
                counted.set(counted.get() + 1);
                seen.next().unwrap_or(Probe::Absent)
            },
            count,
        )
    }

    #[test]
    fn waiting_for_the_started_motus_ends_at_the_first_look_that_finds_it() {
        let (look, count) = looks(vec![Probe::Absent, Probe::Absent, Probe::Ours]);
        assert_eq!(wait_until_served(look, 10, Duration::ZERO), Probe::Ours);
        assert_eq!(count.get(), 3);
    }

    #[test]
    fn waiting_stops_at_a_foreign_pipe_and_after_its_last_try() {
        let (look, count) = looks(vec![Probe::Foreign("other user".into())]);
        assert_eq!(
            wait_until_served(look, 10, Duration::ZERO),
            Probe::Foreign("other user".into())
        );
        assert_eq!(count.get(), 1);
        // The last try finds it, and one past it does not happen.
        let (look, count) = looks(vec![Probe::Absent, Probe::Absent, Probe::Ours]);
        assert_eq!(wait_until_served(look, 3, Duration::ZERO), Probe::Ours);
        assert_eq!(count.get(), 3);
        let (look, count) = looks(vec![
            Probe::Absent,
            Probe::Absent,
            Probe::Absent,
            Probe::Ours,
        ]);
        assert_eq!(wait_until_served(look, 3, Duration::ZERO), Probe::Absent);
        assert_eq!(count.get(), 3);
        let (look, count) = looks(vec![]);
        assert_eq!(wait_until_served(look, 0, Duration::ZERO), Probe::Absent);
        assert_eq!(count.get(), 1, "one look is always made");
    }
}
