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
    /// The daemon didn't answer a call in time (see [`Client::set_call_timeout`]). The
    /// connection stays usable: the late answer is dropped when it comes.
    #[error("takod didn't answer {method} within {secs} s")]
    TimedOut {
        /// The method called.
        method: String,
        /// The limit, in seconds.
        secs: u64,
    },
}

impl ClientError {
    /// The `tako` CLI's exit code for this error (see [`tako_proto::rpc::ErrorCode::exit_code`]).
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Rpc(e) => e.exit_code(),
            Self::Frame(_) | Self::Json(_) => 4,
            Self::Io(_) | Self::Closed | Self::TimedOut { .. } => 1,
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
    call_timeout: Option<std::time::Duration>,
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
            call_timeout: None,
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
        let Some(limit) = self.call_timeout else {
            return self.answer::<M>(&id).await;
        };
        // Reading is cancel safe (a read that loses the race consumes nothing, and frames
        // already read stay in the decoder), so the connection stays good after a timeout.
        tokio::time::timeout(limit, self.answer::<M>(&id))
            .await
            .unwrap_or_else(|_| {
                Err(ClientError::TimedOut {
                    method: M::NAME.to_owned(),
                    secs: limit.as_secs(),
                })
            })
    }

    /// Reads until the answer to call `id`, queueing events that arrive first.
    async fn answer<M: Method>(&mut self, id: &Id) -> Result<M::Result, ClientError> {
        loop {
            match self.read().await? {
                Incoming::Response(r) if r.id.as_ref() == Some(id) || r.id.is_none() => {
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

    /// Limits how long [`Client::call`] waits for its answer; `None` (the default) waits as
    /// long as it takes. A long-lived client (the app) sets one so a stuck call can't hold
    /// every later request behind it.
    pub fn set_call_timeout(&mut self, limit: Option<std::time::Duration>) {
        self.call_timeout = limit;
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

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::Duration;

    use interprocess::local_socket::ListenerOptions;
    use serde_json::json;

    use super::*;

    /// A stand-in takod: answers every request with a hello result, the second one late.
    async fn serve(mut stream: Stream) {
        let mut decoder = Decoder::new();
        let mut chunk = vec![0u8; 4096];
        let mut seen = 0;
        loop {
            while let Some(frame) = decoder.next_frame().unwrap() {
                seen += 1;
                let request: Value = serde_json::from_slice(&frame).unwrap();
                if seen == 2 {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                let answer = json!({
                    "jsonrpc": "2.0",
                    "id": request["id"],
                    "result": {"protocol_version": 1, "daemon_version": "test", "caller": {"kind": "user"}},
                });
                let bytes = frame::encode(&serde_json::to_vec(&answer).unwrap()).unwrap();
                stream.write_all(&bytes).await.unwrap();
            }
            let n = stream.read(&mut chunk).await.unwrap();
            if n == 0 {
                return;
            }
            decoder.push(&chunk[..n]);
        }
    }

    /// A call past its limit fails with `TimedOut`, and the connection still answers the next
    /// call: the late answer is dropped, not taken for the next one's.
    #[test]
    fn a_late_answer_times_out_and_the_client_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let address = dir.path().join("t.sock").to_string_lossy().into_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = ListenerOptions::new()
                .name(address.as_str().to_fs_name::<GenericFilePath>().unwrap())
                .create_tokio()
                .unwrap();
            let server = tokio::spawn(async move { serve(listener.accept().await.unwrap()).await });
            let hello = HelloParams {
                protocol_version: 1,
                client: "test".into(),
                agent: None,
                user_token: None,
            };
            let (mut client, _) = Client::connect(&address, &hello).await.unwrap();
            client.set_call_timeout(Some(Duration::from_millis(100)));
            let late = client.call::<Hello>(&hello).await;
            assert!(
                matches!(&late, Err(ClientError::TimedOut { method, .. }) if method == Hello::NAME),
                "{late:?}"
            );
            client.set_call_timeout(Some(Duration::from_secs(5)));
            let next = client.call::<Hello>(&hello).await.unwrap();
            assert_eq!(next.daemon_version, "test");
            drop(client);
            server.await.unwrap();
        });
    }
}
