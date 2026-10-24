use super::{
    input::{self, Control, Heard, INPUT_QUEUE, Queues, ShellInput},
    ticket::{is_ticket, too_old},
};
use anyhow::Context;
use firemage_guest_protocol::{ClientMessage, DetachReason, ServerMessage, decode_data};
use firemage_wire::{ShellAttachRequest, WebShellSession};
use futures_util::{StreamExt, stream::SplitStream};
use std::time::Duration;
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// How long `close` waits for its frame to leave behind a write already in progress.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// What the guest shell reports once it is running.
#[derive(Debug, PartialEq, Eq)]
pub enum ShellEvent {
    /// Raw PTY bytes, including control sequences.
    Output(Vec<u8>),
    Exit {
        code: Option<i32>,
        signal: Option<i32>,
    },
    /// Server or guest text; untrusted, so callers strip controls before printing it.
    Error(String),
    /// A named session's attachment ended; the session keeps running.
    Detached(DetachReason),
}

/// An interactive guest PTY relayed by the server; frames stay inside this type. A writer task
/// sends client frames, so output keeps being read while the guest holds input back.
pub struct ShellChannel {
    socket: SplitStream<WebSocketStream<reqwest::Upgraded>>,
    input: ShellInput,
    control: mpsc::Sender<Control>,
    size: watch::Sender<Option<(u16, u16)>>,
    writer: JoinHandle<anyhow::Result<()>>,
    heard: Heard,
    is_writer_done: bool,
    is_created: bool,
}

impl Drop for ShellChannel {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

impl crate::Client {
    /// Mints a bearer ticket, upgrades, and waits until the guest has started the shell.
    /// `vm` must be a UUID.
    pub async fn shell_channel(
        &self,
        vm: &str,
        request: &ShellAttachRequest,
    ) -> anyhow::Result<ShellChannel> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        request.validate()?;
        let path = format!("/v1/vms/{vm}/shell/ws");
        let session: WebShellSession = self
            .post(&format!("/v1/vms/{vm}/shell/sessions"), request)
            .await
            .map_err(|error| too_old(error, new_field(request)))?;
        anyhow::ensure!(
            session.url == path,
            "server returned an unexpected shell URL"
        );
        anyhow::ensure!(
            is_ticket(&session.ticket),
            "server returned an invalid shell ticket"
        );
        let (socket, _) = self
            .websocket(&path, &["firemage-shell", &session.ticket])
            .await?;
        let mut channel = ShellChannel::new(socket);
        tokio::time::timeout(READY_TIMEOUT, channel.ready())
            .await
            .context("guest shell did not become ready")??;
        Ok(channel)
    }
}

// The newest request field an older server may refuse.
fn new_field(request: &ShellAttachRequest) -> Option<&'static str> {
    if request.main {
        Some("main")
    } else {
        request.session.as_ref().map(|_| "session")
    }
}

impl ShellChannel {
    fn new(socket: WebSocketStream<reqwest::Upgraded>) -> Self {
        let (sink, socket) = socket.split();
        let (input, input_queue) = mpsc::channel(INPUT_QUEUE);
        let (control, control_queue) = mpsc::channel(2);
        let (size, size_queue) = watch::channel(None);
        let queues = Queues {
            control: control_queue,
            input: input_queue,
            size: size_queue,
        };
        let heard = Heard::new();
        Self {
            socket,
            input: ShellInput(input),
            control,
            size,
            writer: tokio::spawn(input::write(sink, queues, heard.clone())),
            heard,
            is_writer_done: false,
            is_created: true,
        }
    }

    /// A handle that queues input while this channel is borrowed for `next`.
    pub fn input(&self) -> ShellInput {
        self.input.clone()
    }

    /// Queues input, waiting only for room in the queue.
    pub async fn send_input(&self, bytes: &[u8]) -> anyhow::Result<()> {
        self.input.send(bytes).await
    }

    /// Queues a size change without waiting; only the newest unsent size is sent.
    pub fn resize(&self, rows: u16, cols: u16) -> anyhow::Result<()> {
        firemage_guest_protocol::validate_size(rows, cols)?;
        self.size.send_replace(Some((rows, cols)));
        Ok(())
    }

    /// Ends the connection: the guest kills an ephemeral shell and detaches a named session.
    /// Waits briefly for the frame to leave.
    pub async fn close(&mut self) -> anyhow::Result<()> {
        let sent = self.queue_control(ClientMessage::Close).await?;
        tokio::time::timeout(CLOSE_TIMEOUT, sent)
            .await
            .map_err(|_| input::stopped())?
            .map_err(|_| input::stopped())
    }

    /// Asks the guest to detach a named session; `Detached(Requested)` follows. Queued ahead of
    /// pending input, so keystrokes still queued behind a slow program are dropped.
    pub async fn detach(&mut self) -> anyhow::Result<()> {
        self.queue_control(ClientMessage::Detach).await.map(drop)
    }

    async fn queue_control(&self, message: ClientMessage) -> anyhow::Result<oneshot::Receiver<()>> {
        let (sent, done) = oneshot::channel();
        let control = Control { message, sent };
        let queued = tokio::time::timeout(CLOSE_TIMEOUT, self.control.send(control)).await;
        queued
            .map_err(|_| input::stopped())?
            .map_err(|_| input::stopped())?;
        Ok(done)
    }

    /// False when `Attach` joined a named session that already existed.
    pub fn is_created(&self) -> bool {
        self.is_created
    }

    /// The next event, or `None` when the server closed the connection. A failed input write
    /// is reported here too.
    pub async fn next(&mut self) -> anyhow::Result<Option<ShellEvent>> {
        let message = tokio::select! {
            biased;
            message = message(&mut self.socket, &self.heard) => message?,
            ended = &mut self.writer, if !self.is_writer_done => {
                self.is_writer_done = true;
                return Err(match ended {
                    Ok(Err(error)) => error,
                    _ => input::stopped(),
                });
            }
        };
        Ok(match message {
            None => None,
            Some(ServerMessage::Output { data }) => Some(ShellEvent::Output(decode_data(&data)?)),
            Some(ServerMessage::Exit { code, signal }) => Some(ShellEvent::Exit { code, signal }),
            Some(ServerMessage::Error { message }) => Some(ShellEvent::Error(message)),
            Some(ServerMessage::Detached { reason }) => Some(ShellEvent::Detached(reason)),
            Some(ServerMessage::Ready | ServerMessage::Attached { .. }) => {
                anyhow::bail!("guest sent duplicate readiness")
            }
            Some(ServerMessage::Sessions { .. } | ServerMessage::Killed) => {
                anyhow::bail!("guest sent a session reply on a shell connection")
            }
        })
    }

    async fn ready(&mut self) -> anyhow::Result<()> {
        match message(&mut self.socket, &self.heard).await? {
            Some(ServerMessage::Ready) => Ok(()),
            Some(ServerMessage::Attached { created, .. }) => {
                self.is_created = created;
                Ok(())
            }
            Some(ServerMessage::Error { message }) => Err(anyhow::Error::msg(message)),
            Some(_) => anyhow::bail!("guest shell did not send readiness"),
            None => anyhow::bail!("shell connection closed before the guest was ready"),
        }
    }
}

// Tungstenite queues the pong for a ping and flushes it on the next read.
async fn message(
    socket: &mut SplitStream<WebSocketStream<reqwest::Upgraded>>,
    heard: &Heard,
) -> anyhow::Result<Option<ServerMessage>> {
    loop {
        let frame = socket.next().await;
        heard.mark();
        match frame {
            None | Some(Ok(Message::Close(_))) => return Ok(None),
            Some(Ok(Message::Text(text))) => return Ok(Some(serde_json::from_str(&text)?)),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(_)) => anyhow::bail!("shell connections expect JSON text frames"),
            Some(Err(error)) => return Err(error.into()),
        }
    }
}
