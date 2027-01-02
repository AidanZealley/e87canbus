//! How `cancraft` reaches the engine in another process, such as the open app.
//!
//! One JSON value per line over a Unix socket. The engine pushes its state and trace as they
//! change, so a joined [`Engine`] works like one in the same process. Everyone who arrives this
//! way speaks for an agent.

use std::collections::VecDeque;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _, Seek as _, Write as _};
use std::os::unix::net::UnixListener as StdListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};

use crate::investigation::Author;
use crate::state::{State, Trace};
use crate::{Command, CommandError, Done, Engine, Request};

const LOCK: &str = "engine.lock";

/// The right to be the only engine for a project folder, and the socket others join it by.
///
/// The lock file holds the socket's path, because a socket inside a deeply nested project would
/// exceed the system's limit of about 100 characters. The system releases the lock after a crash.
#[derive(Debug)]
pub struct Claim {
    _lock: File,
    path: PathBuf,
    listener: StdListener,
}

impl Claim {
    /// `None` when another process has it.
    pub fn take(investigations: &Path) -> io::Result<Option<Self>> {
        fs::create_dir_all(investigations)?;
        // Not truncated until locked: the path in it may belong to a running engine.
        let mut lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(investigations.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        // A process can hold several claims in tests, so its id alone is not enough.
        let (path, listener) = bind()?;
        lock.set_len(0)?;
        lock.rewind()?;
        write!(lock, "{}", path.display())?;
        Ok(Some(Self {
            _lock: lock,
            path,
            listener,
        }))
    }

    /// Serves until the engine stops. Must be called inside a Tokio runtime.
    pub fn serve(&self, engine: &Engine) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        listener.set_nonblocking(true)?;
        tokio::spawn(listen(UnixListener::from_std(listener)?, engine.visitor()));
        Ok(())
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn bind() -> io::Result<(PathBuf, StdListener)> {
    let process = std::process::id();
    for number in 0.. {
        let path = std::env::temp_dir().join(format!("cancraft-{process}-{number}.sock"));
        match StdListener::bind(&path) {
            Ok(listener) => return Ok((path, listener)),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("there is always another number")
}

/// What a connection needs, without keeping the engine running on its own.
pub struct Visitor {
    pub requests: mpsc::WeakSender<Request>,
    pub state: watch::Receiver<Arc<State>>,
    pub trace: watch::Receiver<Arc<Trace>>,
}

impl Clone for Visitor {
    fn clone(&self) -> Self {
        Self {
            requests: self.requests.clone(),
            state: self.state.clone(),
            trace: self.trace.clone(),
        }
    }
}

impl Visitor {
    async fn run(&self, command: Command) -> Result<Done, CommandError> {
        let Some(requests) = self.requests.upgrade() else {
            return Err(CommandError::Stopped);
        };
        crate::ask(&requests, command, Author::Agent).await
    }
}

/// From the engine to `cancraft`. Each command is answered in turn.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    State(Arc<State>),
    Trace(Arc<Trace>),
    Answer(Result<Done, CommandError>),
}

async fn listen(listener: UnixListener, visitor: Visitor) {
    let mut state = visitor.state.clone();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let visitor = visitor.clone();
                    tokio::spawn(async move {
                        // A broken connection affects only the `cancraft` at the other end.
                        let _ = attend(stream, visitor).await;
                    });
                }
                Err(error) => {
                    eprintln!("cancraft can no longer join: {error}");
                    return;
                }
            },
            // Fails once the engine has stopped.
            _ = state.wait_for(|_| false) => return,
        }
    }
}

async fn attend(stream: UnixStream, mut visitor: Visitor) -> io::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    visitor.state.mark_changed();
    visitor.trace.mark_changed();
    loop {
        let said = tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                let answer = visitor.run(serde_json::from_str(&line)?).await;
                // Sent first, so the other end already sees what its command changed.
                if visitor.state.has_changed().unwrap_or(false) {
                    let state = visitor.state.borrow_and_update().clone();
                    say(&mut writer, &Said::State(state)).await?;
                }
                Said::Answer(answer)
            }
            changed = visitor.state.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                Said::State(visitor.state.borrow_and_update().clone())
            }
            Ok(()) = visitor.trace.changed() => {
                Said::Trace(visitor.trace.borrow_and_update().clone())
            }
        };
        say(&mut writer, &said).await?;
    }
}

async fn say(
    writer: &mut (impl AsyncWriteExt + Unpin),
    message: &impl Serialize,
) -> io::Result<()> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await
}

/// Joins the engine that has claimed this folder, or `None` when none is running.
pub async fn join(investigations: &Path) -> io::Result<Option<Engine>> {
    let mut path = String::new();
    match File::open(investigations.join(LOCK)) {
        Ok(mut lock) => lock.read_to_string(&mut path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let stream = match UnixStream::connect(&path).await {
        Ok(stream) => stream,
        // Left behind by an engine that has gone.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let (reader, writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let (mut state, mut trace) = (None, None);
    let (state, trace) = loop {
        match next(&mut lines).await? {
            Said::State(first) => state = Some(first),
            Said::Trace(first) => trace = Some(first),
            Said::Answer(_) => return Err(io::Error::other("an answer to nothing")),
        }
        if let (Some(state), Some(trace)) = (&state, &trace) {
            break (state.clone(), trace.clone());
        }
    };
    let (state, state_view) = watch::channel(state);
    let (trace, trace_view) = watch::channel(trace);
    let (requests, inbox) = mpsc::channel(64);
    tokio::spawn(async move {
        // When this ends, for any reason, the handle reports that the engine has stopped.
        let _ = follow(lines, writer, inbox, state, trace).await;
    });
    Ok(Some(Engine {
        speaker: Author::Agent,
        requests,
        state: state_view,
        trace: trace_view,
        frames: None,
    }))
}

type Lines = tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>;

async fn next(lines: &mut Lines) -> io::Result<Said> {
    let line = lines.next_line().await?;
    let line = line.ok_or(io::ErrorKind::UnexpectedEof)?;
    Ok(serde_json::from_str(&line)?)
}

async fn follow(
    mut lines: Lines,
    mut writer: impl AsyncWriteExt + Unpin,
    mut inbox: mpsc::Receiver<Request>,
    state: watch::Sender<Arc<State>>,
    trace: watch::Sender<Arc<Trace>>,
) -> io::Result<()> {
    let mut waiting = VecDeque::new();
    loop {
        tokio::select! {
            said = next(&mut lines) => match said? {
                Said::State(latest) => drop(state.send_replace(latest)),
                Said::Trace(latest) => drop(trace.send_replace(latest)),
                Said::Answer(answer) => {
                    let reply: tokio::sync::oneshot::Sender<_> = waiting
                        .pop_front()
                        .ok_or_else(|| io::Error::other("an answer to nothing"))?;
                    let _ = reply.send(answer);
                }
            },
            request = inbox.recv() => {
                let Some(Request { command, reply, .. }) = request else { return Ok(()) };
                say(&mut writer, &command).await?;
                waiting.push_back(reply);
            }
        }
    }
}
