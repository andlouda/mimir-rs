//! The test interface on a Unix socket.

use std::future::Future;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{ControlRequest, ControlResponse, ErrorCode, Response};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedReadHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet};

/// Answers one request. The program supplies it: requests for the core go
/// to the core, requests for the window to the interface.
pub type Handler = Arc<
    dyn Fn(ControlRequest) -> Pin<Box<dyn Future<Output = ControlResponse> + Send>> + Send + Sync,
>;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("the path of the socket is not absolute: {0}")]
    PathNotAbsolute(PathBuf),
    #[error("the directory of the socket is open to other users: {0}")]
    DirectoryNotPrivate(PathBuf),
    #[error("there is something at the path of the socket already: {0}")]
    PathExists(PathBuf),
    #[error("cannot listen on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Longest request line. A paste may be 8 MiB, and JSON writes some bytes
/// as several.
const MAX_LINE: usize = 32 << 20;
/// Clients served at once; further ones are turned away.
const MAX_CONNECTIONS: usize = 8;

/// The running server. Dropping it stops it and removes the socket.
pub struct ControlServer {
    path: PathBuf,
    stop: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl ControlServer {
    /// Starts to listen on `path`. Must be called inside a tokio runtime.
    ///
    /// Only the user who runs the program can connect: the directory of the
    /// socket must be closed to everyone else, the socket itself is, and
    /// every client is asked who it is.
    pub fn bind(path: &Path, handler: Handler) -> Result<Self, ControlError> {
        if !path.is_absolute() {
            return Err(ControlError::PathNotAbsolute(path.to_owned()));
        }
        let io = |source| ControlError::Io {
            path: path.to_owned(),
            source,
        };
        let me = rustix::process::getuid().as_raw();
        let directory = path
            .parent()
            .ok_or_else(|| ControlError::PathNotAbsolute(path.to_owned()))?;
        let metadata = std::fs::metadata(directory).map_err(io)?;
        if metadata.uid() != me || metadata.mode() & 0o077 != 0 {
            return Err(ControlError::DirectoryNotPrivate(directory.to_owned()));
        }
        // Never remove or replace what someone else put there.
        if path.symlink_metadata().is_ok() {
            return Err(ControlError::PathExists(path.to_owned()));
        }

        let listener = std::os::unix::net::UnixListener::bind(path).map_err(io)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
        listener.set_nonblocking(true).map_err(io)?;
        let listener = UnixListener::from_std(listener).map_err(io)?;

        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(accept(listener, handler, stopped, me));
        Ok(Self {
            path: path.to_owned(),
            stop,
            task: Some(task),
        })
    }

    /// Stops listening, ends the connections and removes the socket.
    pub async fn close(mut self) {
        let _ = self.stop.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn accept(
    listener: UnixListener,
    handler: Handler,
    mut stopped: watch::Receiver<bool>,
    me: u32,
) {
    let free = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = stopped.changed() => break,
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    // Out of file descriptors, for example; do not spin.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let same_user = stream.peer_cred().is_ok_and(|peer| peer.uid() == me);
                let Ok(permit) = free.clone().try_acquire_owned() else {
                    continue;
                };
                if same_user {
                    connections.spawn(serve(stream, handler.clone(), permit));
                }
            }
        }
    }
    // Ends the connections that are still open.
    connections.shutdown().await;
}

/// How reading a request line ended.
enum Line {
    Complete,
    /// The client closed the connection.
    End,
    TooLong,
}

/// Reads up to the next line break into `line`, without the break.
async fn read_line(
    reader: &mut BufReader<OwnedReadHalf>,
    line: &mut Vec<u8>,
) -> std::io::Result<Line> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(Line::End);
        }
        match available.iter().position(|byte| *byte == b'\n') {
            Some(end) => {
                line.extend_from_slice(&available[..end]);
                reader.consume(end + 1);
                return Ok(if line.len() > MAX_LINE {
                    Line::TooLong
                } else {
                    Line::Complete
                });
            }
            None => {
                let length = available.len();
                line.extend_from_slice(available);
                reader.consume(length);
                if line.len() > MAX_LINE {
                    return Ok(Line::TooLong);
                }
            }
        }
    }
}

/// Reads a request from a line of JSON.
fn parse(line: &[u8]) -> Result<ControlRequest, String> {
    let value: serde_json::Value =
        serde_json::from_slice(line).map_err(|error| error.to_string())?;
    // The messages would also read from a list with the fields in order;
    // only the documented form is taken.
    if !value.is_object() {
        return Err("a request is a JSON object".to_owned());
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

async fn serve(stream: UnixStream, handler: Handler, _permit: OwnedSemaphorePermit) {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let invalid = |message: String| {
        ControlResponse::Core(Response::Error {
            code: ErrorCode::Invalid,
            message,
        })
    };
    loop {
        line.clear();
        let (response, go_on) = match read_line(&mut reader, &mut line).await {
            Ok(Line::Complete) => match parse(&line) {
                Ok(request) => (handler(request).await, true),
                Err(reason) => (
                    invalid(format!("this line is not a request: {reason}")),
                    true,
                ),
            },
            Ok(Line::TooLong) => (
                invalid(format!("a request has at most {MAX_LINE} bytes")),
                false,
            ),
            Ok(Line::End) | Err(_) => return,
        };
        let Ok(mut bytes) = serde_json::to_vec(&response) else {
            return;
        };
        bytes.push(b'\n');
        if writer.write_all(&bytes).await.is_err() || !go_on {
            return;
        }
    }
}
