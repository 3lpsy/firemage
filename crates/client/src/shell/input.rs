use anyhow::Context;
use firemage_guest_protocol::{ClientMessage, MAX_DATA_BYTES, encode_data};
use futures_util::{Sink, SinkExt};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};
use tokio_tungstenite::tungstenite::{self, Message};

/// Input chunks queued ahead of the socket, each at most `MAX_INPUT_CHUNK` bytes; a full queue
/// makes the sender wait.
pub(super) const INPUT_QUEUE: usize = 8;
/// Largest input chunk, one frame.
pub const MAX_INPUT_CHUNK: usize = MAX_DATA_BYTES;
/// A frame waits while the server is heard from (it pings every 30 s); this long without a
/// word from it ends the connection. The server bounds a guest that takes no input itself.
const STALL: Duration = Duration::from_secs(120);

/// When the server last sent anything; the reader updates it and the writer's stall bound
/// reads it.
#[derive(Clone)]
pub(super) struct Heard(Arc<Mutex<Instant>>);

impl Heard {
    pub(super) fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    pub(super) fn mark(&self) {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner()) = Instant::now();
    }

    fn at(&self) -> Instant {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

/// `Close` or `Detach`, sent ahead of queued input; `sent` hears when it is written.
pub(super) struct Control {
    pub message: ClientMessage,
    pub sent: oneshot::Sender<()>,
}

/// The writer task's inputs; the channel keeps the other ends.
pub(super) struct Queues {
    pub control: mpsc::Receiver<Control>,
    pub input: mpsc::Receiver<Vec<u8>>,
    /// The newest terminal size; sizes nobody sent yet are skipped.
    pub size: watch::Receiver<Option<(u16, u16)>>,
}

/// Queues terminal input for the channel's writer task, so output is read while a write
/// waits. Clones share one queue.
#[derive(Clone)]
pub struct ShellInput(pub(super) mpsc::Sender<Vec<u8>>);

/// Room for one input chunk in the queue.
pub struct InputSlot<'a>(mpsc::Permit<'a, Vec<u8>>);

impl InputSlot<'_> {
    /// Queues one chunk of at most `MAX_INPUT_CHUNK` bytes.
    pub fn send(self, bytes: Vec<u8>) -> anyhow::Result<()> {
        ensure_chunk(&bytes)?;
        self.0.send(bytes);
        Ok(())
    }
}

impl ShellInput {
    /// Waits for room in the queue; cancel-safe, so it can sit in a `select!`.
    pub async fn reserve(&self) -> anyhow::Result<InputSlot<'_>> {
        let permit = self.0.reserve().await.map_err(|_| stopped())?;
        Ok(InputSlot(permit))
    }

    /// Room in the queue if there is any now.
    pub fn try_reserve(&self) -> anyhow::Result<Option<InputSlot<'_>>> {
        match self.0.try_reserve() {
            Ok(permit) => Ok(Some(InputSlot(permit))),
            Err(mpsc::error::TrySendError::Full(())) => Ok(None),
            Err(mpsc::error::TrySendError::Closed(())) => Err(stopped()),
        }
    }

    /// Queues `bytes` in chunks, so the queue bound is in bytes and control frames can go
    /// ahead of the rest.
    pub async fn send(&self, bytes: &[u8]) -> anyhow::Result<()> {
        for chunk in bytes.chunks(MAX_INPUT_CHUNK) {
            self.reserve().await?.send(chunk.to_vec())?;
        }
        Ok(())
    }
}

fn ensure_chunk(bytes: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        bytes.len() <= MAX_INPUT_CHUNK,
        "input chunks are at most {MAX_INPUT_CHUNK} bytes"
    );
    Ok(())
}

pub(super) fn stopped() -> anyhow::Error {
    anyhow::anyhow!("shell connection stopped accepting input")
}

/// Writes control frames, then the newest size, then queued input, until every sender is gone.
pub(super) async fn write<S>(mut sink: S, mut queues: Queues, heard: Heard) -> anyhow::Result<()>
where
    S: Sink<Message, Error = tungstenite::Error> + Unpin,
{
    let mut is_sizing = true;
    loop {
        tokio::select! {
            biased;
            Some(control) = queues.control.recv() => {
                send(&mut sink, &control.message, &heard).await?;
                let _ = control.sent.send(());
            }
            changed = queues.size.changed(), if is_sizing => match changed {
                Ok(()) => {
                    let size = *queues.size.borrow_and_update();
                    if let Some((rows, cols)) = size {
                        send(&mut sink, &ClientMessage::Resize { rows, cols }, &heard).await?;
                    }
                }
                Err(_) => is_sizing = false,
            },
            Some(bytes) = queues.input.recv() => {
                let data = encode_data(&bytes);
                send(&mut sink, &ClientMessage::Input { data }, &heard).await?;
            }
            else => return Ok(()),
        }
    }
}

async fn send<S>(sink: &mut S, message: &ClientMessage, heard: &Heard) -> anyhow::Result<()>
where
    S: Sink<Message, Error = tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(message)?;
    let started = Instant::now();
    let mut send = sink.send(Message::Text(text.into()));
    loop {
        let deadline = heard.at().max(started) + STALL;
        match tokio::time::timeout_at(deadline, &mut send).await {
            Ok(sent) => return sent.context("shell connection failed"),
            Err(_) if heard.at().max(started) + STALL <= Instant::now() => return Err(stopped()),
            Err(_) => {}
        }
    }
}
