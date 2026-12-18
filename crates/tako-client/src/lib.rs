//! Tako's async RPC client for the daemon's local socket, shared by the CLI and the app.
//!
//! [`Client::connect`] opens the socket (a Unix socket path, or a Windows named pipe such as
//! `\\.\pipe\tako-<user>`) and says hello; then [`Client::call`] runs typed methods from
//! [`tako_proto::methods`], and [`Client::next_event`] reads subscription events.

pub mod launch;
pub mod paths;

use std::collections::VecDeque;

use interprocess::local_socket::GenericFilePath;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use serde::Serialize as _;
use serde_json::Value;
use tako_proto::frame::{self, Decoder, FrameError};
use tako_proto::methods::{EVENT, EventParams, Hello, HelloParams, HelloResult, Method};
use tako_proto::rpc::{ErrorObject, Id, Incoming, Request, Version};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Why a call failed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The socket failed.
    #[error("can't reach takod: {0}")]
    Io(#[from] std::io::Error),
    /// The daemon closed the connection.
    #[error("takod closed the connection")]
    Closed,
    /// A frame from the daemon was malformed.
    #[error("bad frame from takod: {0}")]
    Frame(#[from] FrameError),
    /// A message from the daemon wasn't the JSON expected.
    #[error("bad message from takod: {0}")]
    Json(#[from] serde_json::Error),
    /// The daemon answered with an error.
    #[error(transparent)]
    Rpc(#[from] ErrorObject),
}

impl ClientError {
    /// The `tako` CLI's exit code for this error (see [`tako_proto::rpc::ErrorCode::exit_code`]).
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Rpc(e) => e.exit_code(),
            Self::Frame(_) | Self::Json(_) => 4,
            Self::Io(_) | Self::Closed => 1,
        }
    }
}

/// A connection to takod.
#[derive(Debug)]
pub struct Client {
    stream: Stream,
    decoder: Decoder,
    next_id: i64,
    events: VecDeque<EventParams>,
}

impl Client {
    /// Connects to `address` and says hello.
    ///
    /// # Errors
    ///
    /// [`ClientError`]; a refused hello (wrong version, bad token) is [`ClientError::Rpc`].
    pub async fn connect(
        address: &str,
        hello: &HelloParams,
    ) -> Result<(Self, HelloResult), ClientError> {
        let name = address.to_fs_name::<GenericFilePath>()?;
        let stream = Stream::connect(name).await?;
        let mut client = Self {
            stream,
            decoder: Decoder::new(),
            next_id: 0,
            events: VecDeque::new(),
        };
        let result = client.call::<Hello>(hello).await?;
        Ok((client, result))
    }

    /// Calls method `M`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Result, ClientError> {
        self.next_id += 1;
        let id = Id::Number(self.next_id);
        let params = params.serialize(serde_json::value::Serializer)?;
        let request = Request {
            jsonrpc: Version::V2,
            id: Some(id.clone()),
            method: M::NAME.to_owned(),
            params: (!params.is_null()).then_some(params),
        };
        self.send(&serde_json::to_vec(&request)?).await?;
        loop {
            match self.read().await? {
                Incoming::Response(r) if r.id.as_ref() == Some(&id) || r.id.is_none() => {
                    if let Some(error) = r.error {
                        return Err(error.into());
                    }
                    return Ok(serde_json::from_value(r.result.unwrap_or(Value::Null))?);
                }
                Incoming::Response(_) => {}
                Incoming::Notification(n) => self.queue(n)?,
            }
        }
    }

    /// The next subscription event, waiting for one if none is queued.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn next_event(&mut self) -> Result<EventParams, ClientError> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(event);
            }
            match self.read().await? {
                Incoming::Notification(n) => self.queue(n)?,
                Incoming::Response(_) => {}
            }
        }
    }

    fn queue(&mut self, n: Request) -> Result<(), ClientError> {
        if n.method == EVENT {
            self.events
                .push_back(serde_json::from_value(n.params.unwrap_or(Value::Null))?);
        }
        Ok(())
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), ClientError> {
        self.stream.write_all(&frame::encode(payload)?).await?;
        self.stream.flush().await?;
        Ok(())
    }

    async fn read(&mut self) -> Result<Incoming, ClientError> {
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            if let Some(payload) = self.decoder.next_frame()? {
                // Parsed once into a value, then by shape: the untagged `Incoming` would buffer
                // a large answer (a 5,000-task board) a second time.
                let value: Value = serde_json::from_slice(&payload)?;
                return Ok(if value.get("method").is_some() {
                    Incoming::Notification(serde_json::from_value(value)?)
                } else {
                    Incoming::Response(serde_json::from_value(value)?)
                });
            }
            let n = self.stream.read(&mut chunk).await?;
            if n == 0 {
                return Err(ClientError::Closed);
            }
            self.decoder.push(&chunk[..n]);
        }
    }
}
