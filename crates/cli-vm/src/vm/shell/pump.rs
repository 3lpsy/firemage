use super::{
    detach::{DetachMatcher, HOLD},
    outcome::Outcome,
    terminal::{set_alternate, window_size},
};
use firemage_client::{
    DetachReason, MAX_INPUT_CHUNK, ShellChannel, ShellEvent, ShellInput, TerminalModes,
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
};
use tokio::{
    signal::unix::{Signal, SignalKind, signal},
    sync::mpsc,
    time::Instant,
};

/// Terminal input read ahead of a full queue, so the detach keys still work behind a paste
/// that waits for a slow program. Stdin is not read past it.
const LOOKAHEAD: usize = 1 << 20;

/// Signal streams, installed before raw mode so a signal from then on is queued for the pump
/// instead of killing the process with the terminal still raw.
pub struct Signals {
    resize: Signal,
    interrupt: Signal,
    quit: Signal,
    terminate: Signal,
    hangup: Signal,
}

impl Signals {
    pub fn install() -> anyhow::Result<Self> {
        Ok(Self {
            resize: signal(SignalKind::window_change())?,
            interrupt: signal(SignalKind::interrupt())?,
            quit: signal(SignalKind::quit())?,
            terminate: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
        })
    }
}

/// Relays the local terminal until the guest exits, the connection fails, a signal arrives, or
/// `detach` sees its sequence. Raw mode turns Ctrl-C into a byte, so stop signals only come
/// from kill(1) or a closed terminal.
pub async fn run(
    channel: &mut ShellChannel,
    signals: &mut Signals,
    mut detach: DetachMatcher,
) -> anyhow::Result<Outcome> {
    let mut stdin = spawn_stdin();
    let input = channel.input();
    // Input the full queue has not taken, already past the detach matcher.
    let mut backlog = VecDeque::new();
    let mut modes = TerminalModes::default();
    let mut received = 0u64;
    let mut hold_until: Option<Instant> = None;
    let Signals {
        resize,
        interrupt,
        quit,
        terminate,
        hangup,
    } = signals;
    let number = loop {
        tokio::select! {
            chunk = stdin.recv(), if backlog.len() < LOOKAHEAD => match chunk {
                Some(bytes) => {
                    let (forward, is_detached) = detach.feed(&bytes);
                    // Input the queue has not taken at a detach is dropped.
                    if is_detached {
                        return detached(channel).await;
                    }
                    backlog.extend(forward);
                    queue(&input, &mut backlog)?;
                    hold_until = detach.is_holding().then(|| hold_until.unwrap_or_else(|| Instant::now() + HOLD));
                }
                None => {
                    let _ = channel.close().await;
                    anyhow::bail!("stdin closed");
                }
            },
            slot = input.reserve(), if !backlog.is_empty() => {
                slot?.send(take_chunk(&mut backlog))?;
                queue(&input, &mut backlog)?;
            }
            _ = tokio::time::sleep_until(hold_until.unwrap_or_else(Instant::now)), if hold_until.is_some() => {
                hold_until = None;
                backlog.extend(detach.flush());
                queue(&input, &mut backlog)?;
            }
            _ = resize.recv() => {
                let (rows, cols) = window_size();
                channel.resize(rows, cols)?;
            }
            _ = interrupt.recv() => break libc::SIGINT,
            _ = quit.recv() => break libc::SIGQUIT,
            _ = terminate.recv() => break libc::SIGTERM,
            _ = hangup.recv() => break libc::SIGHUP,
            event = channel.next() => match event? {
                Some(ShellEvent::Output(bytes)) => {
                    modes.scan(received, &bytes);
                    received += bytes.len() as u64;
                    set_alternate(modes.is_alternate());
                    let mut stdout = std::io::stdout().lock();
                    stdout.write_all(&bytes)?;
                    stdout.flush()?;
                }
                Some(ShellEvent::Exit { code, signal }) => return Ok(Outcome::Exited { code, signal }),
                Some(ShellEvent::Detached(reason)) => return Ok(Outcome::Detached(reason)),
                Some(ShellEvent::Error(message)) => anyhow::bail!(message),
                None => anyhow::bail!("shell connection closed without an exit status"),
            },
        }
    };
    let _ = channel.close().await;
    Ok(Outcome::Signal(number))
}

// Moves the backlog into the queue until it is full.
fn queue(input: &ShellInput, backlog: &mut VecDeque<u8>) -> anyhow::Result<()> {
    while !backlog.is_empty() {
        let Some(slot) = input.try_reserve()? else {
            break;
        };
        slot.send(take_chunk(backlog))?;
    }
    Ok(())
}

fn take_chunk(backlog: &mut VecDeque<u8>) -> Vec<u8> {
    let count = backlog.len().min(MAX_INPUT_CHUNK);
    backlog.drain(..count).collect()
}

// Sends `Detach` and waits briefly for the guest's answer; output meanwhile is dropped.
async fn detached(channel: &mut ShellChannel) -> anyhow::Result<Outcome> {
    channel.detach().await?;
    let answer = async {
        loop {
            match channel.next().await {
                Ok(Some(ShellEvent::Output(_))) => {}
                Ok(Some(ShellEvent::Exit { code, signal })) => {
                    return Outcome::Exited { code, signal };
                }
                _ => return Outcome::Detached(DetachReason::Requested),
            }
        }
    };
    let timeout = tokio::time::timeout(std::time::Duration::from_secs(2), answer).await;
    Ok(timeout.unwrap_or(Outcome::Detached(DetachReason::Requested)))
}

// A thread, not tokio stdin: a blocking read cannot be cancelled, and O_NONBLOCK on fd 0 would
// leak into the parent shell. The process exits without joining it.
fn spawn_stdin() -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel(8);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = vec![0; 16 * 1024];
        loop {
            match stdin.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    if sender.blocking_send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    receiver
}
