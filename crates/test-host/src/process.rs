//! Bounded child processes: every command has a deadline and a capped capture, so a hung tool
//! fails its scenario instead of the whole guest job. Ordinary commands also end on a stop
//! request; cleanup commands (`*_through_stop`) run to completion so disposal still happens.

use anyhow::{Context, bail};
use std::{
    io::{Read, Write},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

const CAPTURE_LIMIT: u64 = 8 * 1024 * 1024;
// A grandchild may keep a pipe open after the child exits; its output is not waited for.
const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// Runs `command` within `timeout`, capturing both streams whatever its exit status.
pub fn output(command: &mut Command, timeout: Duration) -> anyhow::Result<Output> {
    run(command, None, timeout, true)
}

/// As [`output`], writing `input` to the command's stdin.
pub fn output_with_input(
    command: &mut Command,
    input: &[u8],
    timeout: Duration,
) -> anyhow::Result<Output> {
    run(command, Some(input), timeout, true)
}

/// As [`output`], ignoring stop requests: for disposal, which must finish.
pub fn output_through_stop(command: &mut Command, timeout: Duration) -> anyhow::Result<Output> {
    run(command, None, timeout, false)
}

/// Runs `command` and fails with its output's tail unless it exits zero.
pub fn checked(command: &mut Command, timeout: Duration) -> anyhow::Result<Output> {
    let program = describe(command);
    let output = output(command, timeout)?;
    ensure_success(&program, &output)?;
    Ok(output)
}

pub fn ensure_success(program: &str, output: &Output) -> anyhow::Result<()> {
    if !output.status.success() {
        bail!(
            "`{program}` failed ({}): {}{}",
            output.status,
            tail(&output.stdout),
            tail(&output.stderr)
        );
    }
    Ok(())
}

/// The last two KiB of a stream, for error messages.
pub fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let start = text
        .char_indices()
        .rev()
        .nth(2047)
        .map_or(0, |(index, _)| index);
    text[start..].trim().to_owned()
}

pub fn describe(command: &Command) -> String {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout: Duration,
    is_stoppable: bool,
) -> anyhow::Result<Output> {
    let program = describe(command);
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("`{program}` did not start"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = if is_stoppable {
        wait(&mut child, timeout)
    } else {
        wait_through_stop(&mut child, timeout)
    }
    .with_context(|| format!("`{program}`"))?;
    let deadline = Instant::now() + DRAIN_GRACE;
    Ok(Output {
        status,
        stdout: collect(stdout, deadline),
        stderr: collect(stderr, deadline),
    })
}

/// Waits for `child`, killing it once `timeout` passes or the lane asks to stop.
pub fn wait(child: &mut Child, timeout: Duration) -> anyhow::Result<ExitStatus> {
    supervise(child, timeout, true)
}

/// As [`wait`], ignoring stop requests.
pub fn wait_through_stop(child: &mut Child, timeout: Duration) -> anyhow::Result<ExitStatus> {
    supervise(child, timeout, false)
}

fn supervise(
    child: &mut Child,
    timeout: Duration,
    is_stoppable: bool,
) -> anyhow::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let is_stopped = is_stoppable && crate::lane::is_stop_requested();
        if is_stopped || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            if is_stopped {
                bail!("stopped by the guest lane");
            }
            bail!("timed out after {} s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn drain<R: Read + Send + 'static>(stream: Option<R>) -> Option<Receiver<Vec<u8>>> {
    stream.map(|stream| {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let mut limited = stream.take(CAPTURE_LIMIT);
            let _ = limited.read_to_end(&mut bytes);
            let _ = sender.send(bytes);
            // Keep reading past the cap so the child never blocks on a full pipe.
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
        });
        receiver
    })
}

fn collect(receiver: Option<Receiver<Vec<u8>>>, deadline: Instant) -> Vec<u8> {
    receiver
        .and_then(|receiver| {
            receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()
        })
        .unwrap_or_default()
}
