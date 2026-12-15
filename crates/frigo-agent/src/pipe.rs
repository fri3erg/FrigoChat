//! The way from an assistant's program to the running app: a pipe that only this Windows user can open.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines,
    ReadHalf, WriteHalf, split,
};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::Instant;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

use crate::mcp::{self, Request};
use crate::{Agent, Caller};

const LONGEST_LINE: u64 = 16 * 1024 * 1024;
const APP_STARTS_WITHIN: Duration = Duration::from_secs(20);
const LOOK_EVERY: Duration = Duration::from_millis(200);
const PIPE_BUSY: i32 = 231;
const NAME_IS_FREE_WITHIN: Duration = Duration::from_secs(10);

pub fn name() -> Result<String> {
    Ok(format!(r"\\.\pipe\FrigoChat-{}", user_sid()?))
}

/// Answers everybody who connects, for as long as the app runs.
pub async fn serve(agent: Arc<Agent>, name: &str) -> Result<()> {
    // Ends with this function, so that nobody stays connected to an app that no longer listens.
    let mut conversations = JoinSet::new();
    let end = Instant::now() + NAME_IS_FREE_WITHIN;
    let mut free = loop {
        match listen(name, true) {
            Ok(pipe) => break pipe,
            // Assistants that were connected to an app that has just ended still hold the name.
            Err(_) if Instant::now() < end => tokio::time::sleep(LOOK_EVERY).await,
            Err(e) => return Err(e).context("could not open the pipe for assistants"),
        }
    };
    loop {
        let connected = free.connect().await;
        // There must always be one to connect to.
        let client = std::mem::replace(&mut free, listen(name, false)?);
        if connected.is_ok() {
            conversations.spawn(converse(agent.clone(), client));
        }
        while conversations.try_join_next().is_some() {}
    }
}

fn listen(name: &str, first: bool) -> Result<NamedPipeServer> {
    // Full access for this user, and nobody else.
    let rules = HSTRING::from(format!("D:P(A;;GA;;;{})", user_sid()?));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the descriptor is written by Windows and freed below, after the pipe has been made from it.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &rules,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let pipe = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>());
        LocalFree(Some(HLOCAL(descriptor.0)));
        Ok(pipe?)
    }
}

fn user_sid() -> Result<String> {
    // SAFETY: every buffer outlives the calls that use it, and what Windows allocates is freed.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // Larger than any SID, and aligned for the structure at its start.
        let mut buffer = [0u64; 32];
        let mut length = 0;
        let found = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        found?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid?)
    }
}

async fn converse(agent: Arc<Agent>, client: NamedPipeServer) {
    let (reader, writer) = split(client);
    let (mut reader, writer) = (BufReader::new(reader), Arc::new(Mutex::new(writer)));
    // Set by the first line only: an assistant at the PC (`None`), or the check with its token.
    let mut token: Option<Option<String>> = None;
    loop {
        let mut line = Vec::new();
        let read = (&mut reader)
            .take(LONGEST_LINE)
            .read_until(b'\n', &mut line)
            .await;
        if !matches!(read, Ok(n) if n > 0) || line.last() != Some(&b'\n') {
            return;
        }
        let line = String::from_utf8_lossy(&line).trim().to_string();
        if token.is_none() {
            let given = Request::parse(&line)
                .ok()
                .and_then(|r| r.token().map(|t| t.unwrap_or_default().to_string()));
            let first = given.is_some();
            token = Some(given);
            if first {
                continue;
            }
        }
        // Asked again for every line: a check that has ended loses what it was allowed.
        let caller = match token.as_ref().and_then(Option::as_deref) {
            Some(token) => agent.caller(Some(token)),
            None => Caller::Pc,
        };
        let (agent, writer) = (agent.clone(), writer.clone());
        // Not part of this conversation: what has begun must end, even if the assistant goes away.
        tokio::spawn(async move {
            if let Some(answer) = agent.answer_as(&line, caller).await {
                // Fails when nobody listens any more.
                let _ = write_line(&mut *writer.lock().await, &answer).await;
            }
        });
    }
}

async fn write_line(writer: &mut (impl AsyncWrite + Unpin), line: &str) -> std::io::Result<()> {
    writer.write_all(format!("{line}\n").as_bytes()).await?;
    writer.flush().await
}

/// What `frigochat.exe mcp` does: passes the use of tools on to the app, starting it if needed, and answers the rest
/// itself, so that opening an assistant alone doesn't start the app. With the check's token, offers only its tools.
pub async fn forward<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    input: R,
    output: W,
    name: &str,
    start_app: impl Fn() -> Result<()>,
    token: Option<String>,
) -> Result<()> {
    let mut input = BufReader::new(input).lines();
    let mut forwarder = Forwarder {
        output,
        name,
        start_app,
        token,
        app: None,
        waiting: HashMap::new(),
    };
    let mut open = true;
    while open || !forwarder.waiting.is_empty() {
        tokio::select! {
            line = input.next_line(), if open => match line? {
                Some(line) => forwarder.pass_on(line).await?,
                None => open = false,
            },
            answer = next_answer(&mut forwarder.app) => match answer {
                Some(answer) => forwarder.pass_back(&answer).await?,
                None => forwarder.lost().await?,
            },
        }
    }
    Ok(())
}

type App = (
    Lines<BufReader<ReadHalf<NamedPipeClient>>>,
    WriteHalf<NamedPipeClient>,
);

/// `None` when the connection is lost. Waits for ever if there is none.
async fn next_answer(app: &mut Option<App>) -> Option<String> {
    match app {
        Some((lines, _)) => lines.next_line().await.ok().flatten(),
        None => std::future::pending().await,
    }
}

struct Forwarder<'a, W, S> {
    output: W,
    name: &'a str,
    start_app: S,
    token: Option<String>,
    app: Option<App>,
    /// Requests without an answer yet, by id.
    waiting: HashMap<String, Waiting>,
}

struct Waiting {
    id: Value,
    line: String,
    /// Whether it can be sent again if the connection is lost. Only once.
    repeat: bool,
}

impl<W: AsyncWrite + Unpin, S: Fn() -> Result<()>> Forwarder<'_, W, S> {
    async fn pass_on(&mut self, line: String) -> Result<()> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let request = match Request::parse(&line) {
            Ok(request) => request,
            Err(refusal) => return Ok(write_line(&mut self.output, &refusal).await?),
        };
        if !request.is_for_app() {
            let caller = match &self.token {
                None => Caller::Pc,
                Some(t) if t.starts_with(mcp::REQUEST_TOKEN) => Caller::Request,
                Some(_) => Caller::Check,
            };
            if let Some(answer) = request.answer_without_app(caller) {
                write_line(&mut self.output, &answer).await?;
            }
            return Ok(());
        }
        let repeat = request.can_be_repeated();
        let Some(id) = request.id else { return Ok(()) };
        self.ask(Waiting { id, line, repeat }).await
    }

    async fn ask(&mut self, request: Waiting) -> Result<()> {
        if self.app.is_none() {
            let connected = match connect(self.name, &self.start_app).await {
                Ok(mut app) => match &self.token {
                    Some(token) => {
                        let line = serde_json::json!({ "jsonrpc": "2.0", "method": mcp::CALLER, "params": { "token": token } });
                        write_line(&mut app.1, &line.to_string())
                            .await
                            .map(|()| app)
                            .map_err(anyhow::Error::from)
                    }
                    None => Ok(app),
                },
                Err(e) => Err(e),
            };
            match connected {
                Ok(app) => self.app = Some(app),
                Err(_) => {
                    let why = "FrigoChat is not running and could not be started.";
                    return self.refuse(&request.id, why).await;
                }
            }
        }
        let (_, writer) = self.app.as_mut().expect("connected above");
        let written = write_line(writer, &request.line).await;
        self.waiting.insert(request.id.to_string(), request);
        match written {
            Ok(()) => Ok(()),
            Err(_) => Box::pin(self.lost()).await,
        }
    }

    async fn pass_back(&mut self, answer: &str) -> Result<()> {
        if let Ok(answer) = serde_json::from_str::<Value>(answer) {
            self.waiting.remove(&answer["id"].to_string());
        }
        Ok(write_line(&mut self.output, answer).await?)
    }

    /// The app has ended, perhaps to be updated.
    async fn lost(&mut self) -> Result<()> {
        self.app = None;
        for (_, request) in std::mem::take(&mut self.waiting) {
            if request.repeat {
                let again = Waiting {
                    repeat: false,
                    ..request
                };
                self.ask(again).await?;
            } else {
                let why =
                    "The connection to FrigoChat was lost. Check in FrigoChat before trying again.";
                self.refuse(&request.id, why).await?;
            }
        }
        Ok(())
    }

    async fn refuse(&mut self, id: &Value, why: &str) -> Result<()> {
        Ok(write_line(&mut self.output, &mcp::error(id, -32000, why)).await?)
    }
}

async fn connect(name: &str, start_app: &impl Fn() -> Result<()>) -> Result<App> {
    let end = Instant::now() + APP_STARTS_WITHIN;
    let mut started = false;
    loop {
        match ClientOptions::new().open(name) {
            Ok(pipe) => {
                let (reader, writer) = split(pipe);
                return Ok((BufReader::new(reader).lines(), writer));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !started {
                    start_app()?;
                    started = true;
                }
            }
            // Between two others who connect.
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {}
            Err(e) => return Err(e.into()),
        }
        if Instant::now() >= end {
            bail!("FrigoChat did not start in time");
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

#[cfg(test)]
#[path = "pipe_tests.rs"]
mod tests;
