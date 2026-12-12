//! The job account runs a harness's cases as a root session through `sudo -n`. The executor's
//! process-group kill cannot reach root processes, so the session keeps its own budget, stops
//! when its stdin lifeline closes, and this side kills its process group if it overstays.

use super::{Outcome, signals::SESSION_PREFIX};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    time::{Duration, Instant},
};

/// Marks the root session's report line on its stdout; every other line is diagnostics.
pub const OUTCOME_PREFIX: &str = "firemage-test-host-outcome ";
const STDOUT_LIMIT: u64 = 1024 * 1024;
// A stopped session still disposes its guests and server before it exits.
const TERMINATION_GRACE: Duration = Duration::from_secs(300);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionReport {
    pub cases: Vec<(String, Outcome)>,
    pub is_host_clean: bool,
}

/// Root side: prints the session's report as its final stdout line.
pub fn report(cases: Vec<(String, Outcome)>, is_host_clean: bool) -> anyhow::Result<()> {
    let line = serde_json::to_string(&SessionReport {
        cases,
        is_host_clean,
    })?;
    println!("{OUTCOME_PREFIX}{line}");
    Ok(())
}

enum Line {
    Session(u32),
    Report(String),
}

/// Job-account side: runs `program arguments` as root and returns its report. After `patience`
/// (the session's own budget plus its disposal) the session gets SIGTERM, and after a grace its
/// whole process group gets SIGKILL; a killed session reports nothing and counts as unclean.
pub fn run_privileged(
    program: &Path,
    arguments: &[OsString],
    patience: Duration,
) -> anyhow::Result<(Vec<(String, Outcome)>, bool)> {
    let mut child = Command::new("sudo")
        .args(["-n", "--"])
        .arg(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("sudo did not start")?;
    let lifeline = child.stdin.take();
    let lines = read_lines(child.stdout.take().context("session stdout")?);
    let mut session = None;
    let mut report = None;
    let is_on_time = supervise(&mut child, patience, &lines, &mut session, &mut report)?;
    drop(lifeline);
    let deadline = Instant::now() + Duration::from_secs(5);
    while report.is_none() {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Line::Report(line)) => report = Some(line),
            Ok(Line::Session(_)) => {}
            Err(_) => break,
        }
    }
    let line = report.context("the root session printed no report")?;
    let report: SessionReport =
        serde_json::from_str(&line).context("unreadable root session report")?;
    if !is_on_time {
        eprintln!("the root session overstayed {} s", patience.as_secs());
    }
    Ok((report.cases, report.is_host_clean && is_on_time))
}

fn read_lines(stdout: impl Read + Send + 'static) -> Receiver<Line> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout.take(STDOUT_LIMIT)).lines() {
            let Ok(line) = line else { break };
            let message = if let Some(pid) = line.strip_prefix(SESSION_PREFIX) {
                pid.trim().parse().ok().map(Line::Session)
            } else {
                line.strip_prefix(OUTCOME_PREFIX)
                    .map(|report| Line::Report(report.to_owned()))
            };
            match message {
                Some(message) => {
                    let _ = sender.send(message);
                }
                None => eprintln!("{line}"),
            }
        }
    });
    receiver
}

// True when the session exited on its own within `patience`.
fn supervise(
    child: &mut Child,
    patience: Duration,
    lines: &Receiver<Line>,
    session: &mut Option<u32>,
    report: &mut Option<String>,
) -> anyhow::Result<bool> {
    let deadline = Instant::now() + patience;
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            return Ok(true);
        }
        receive(lines, session, report);
    }
    // SIGTERM to the session alone, so it still disposes what its children hold.
    signal(
        session.map_or(child.id().to_string(), |pid| pid.to_string()),
        "TERM",
    );
    let grace = Instant::now() + TERMINATION_GRACE;
    while Instant::now() < grace {
        if child.try_wait()?.is_some() {
            return Ok(false);
        }
        receive(lines, session, report);
    }
    if let Some(pid) = *session {
        signal(format!("-{pid}"), "KILL");
    }
    signal(child.id().to_string(), "KILL");
    if crate::process::wait_through_stop(child, Duration::from_secs(30)).is_err() {
        bail!("the root session survived SIGKILL");
    }
    Ok(false)
}

fn signal(target: String, name: &str) {
    let status = Command::new("sudo")
        .args(["-n", "kill", "-s", name, "--", &target])
        .stdin(Stdio::null())
        .status();
    if !status.is_ok_and(|status| status.success()) {
        eprintln!("could not send SIG{name} to {target}");
    }
}

// Takes one announcement, or waits briefly; a closed stream leaves only the exit to watch.
fn receive(lines: &Receiver<Line>, session: &mut Option<u32>, report: &mut Option<String>) {
    match lines.recv_timeout(Duration::from_millis(200)) {
        Ok(Line::Session(pid)) => *session = Some(pid),
        Ok(Line::Report(line)) => *report = Some(line),
        Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(200)),
    }
}
