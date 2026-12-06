//! The unix socket: JSON lines in, JSON lines out.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use sietch_proto::{Envelope, Event, Failure, PROTOCOL, Reply, Request, Response};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::sync::mpsc;

use crate::core::{CoreMsg, CoreSender};

/// Accepts clients until the listener fails.
pub async fn serve(listener: UnixListener, to_core: CoreSender) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(connection(stream, to_core.clone()));
            }
            Err(err) => {
                eprintln!("can't accept a connection: {err}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

async fn write_line(writer: &mut tokio::net::unix::OwnedWriteHalf, reply: &Reply) -> bool {
    let Ok(mut line) = serde_json::to_string(reply) else {
        return false;
    };
    line.push('\n');
    writer.write_all(line.as_bytes()).await.is_ok()
}

async fn connection(stream: tokio::net::UnixStream, to_core: CoreSender) {
    let (read, mut write) = stream.into_split();
    let mut lines = tokio::io::BufReader::new(read).lines();
    let Ok(Some(line)) = lines.next_line().await else {
        return;
    };
    let request = match serde_json::from_str::<Envelope>(&line) {
        Ok(envelope) if envelope.protocol == PROTOCOL => envelope.request,
        Ok(envelope) => {
            let failure = Failure::new(format!(
                "this sietch speaks protocol {}, but the daemon speaks {PROTOCOL}; restart the \
                 daemon after upgrading (`systemctl --user restart sietch`)",
                envelope.protocol
            ));
            write_line(&mut write, &Reply::Error(failure)).await;
            return;
        }
        Err(err) => {
            let failure = Failure::new(format!("the daemon can't read the request: {err}"));
            write_line(&mut write, &Reply::Error(failure)).await;
            return;
        }
    };
    let (reply, mut replies) = mpsc::unbounded_channel();
    if to_core.send(CoreMsg::Request { request, reply }).is_err() {
        return;
    }
    while let Some(reply) = replies.recv().await {
        let last = !matches!(reply, Reply::Event(_));
        if !write_line(&mut write, &reply).await || last {
            break;
        }
    }
}

/// Why a client got no answer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(
        "the sietch daemon isn't running; start it with `systemctl --user start sietch.socket`, \
         or run `sietch daemon`"
    )]
    NotRunning { socket: PathBuf },
    #[error("lost the connection to the daemon")]
    Io(#[from] std::io::Error),
    #[error("the daemon sent something this sietch can't read: {0}")]
    Unreadable(String),
    #[error("{}", .0.message)]
    Failed(Failure),
}

/// A connection to the daemon, for one request.
pub struct Client {
    socket: PathBuf,
}

impl Client {
    pub fn new(socket: &Path) -> Self {
        Self {
            socket: socket.to_owned(),
        }
    }

    /// Sends `request` and returns the final response, passing every event
    /// before it to `on_event`.
    pub fn request(
        &self,
        request: Request,
        mut on_event: impl FnMut(Event),
    ) -> Result<Response, ClientError> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                ClientError::NotRunning {
                    socket: self.socket.clone(),
                }
            }
            _ => ClientError::Io(err),
        })?;
        let envelope = Envelope {
            protocol: PROTOCOL,
            request,
        };
        let mut line = serde_json::to_string(&envelope)
            .map_err(|err| ClientError::Unreadable(err.to_string()))?;
        line.push('\n');
        stream.write_all(line.as_bytes())?;
        let mut reader = BufReader::new(stream);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Err(ClientError::Io(std::io::ErrorKind::UnexpectedEof.into()));
            }
            match serde_json::from_str::<Reply>(&line)
                .map_err(|err| ClientError::Unreadable(err.to_string()))?
            {
                Reply::Event(event) => on_event(event),
                Reply::Done(response) => return Ok(*response),
                Reply::Error(failure) => return Err(ClientError::Failed(failure)),
            }
        }
    }
}
