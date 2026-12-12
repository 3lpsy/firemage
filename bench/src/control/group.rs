#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use std::fs;
use std::process::Child;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Members of a process group, reaping zombies this process owns along the way.
fn group_members(group: i32) -> Vec<i32> {
    let mut remaining = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return remaining;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(fields) = stat_fields(&stat) else {
            continue;
        };
        if fields.get(2).and_then(|value| value.parse::<i32>().ok()) != Some(group)
            || fields.get(3).and_then(|value| value.parse::<i32>().ok()) != Some(group)
        {
            continue;
        }
        if fields[0] == "Z" {
            // SAFETY: a non-blocking wait on a pid; failure means it is not our child.
            unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        }
        if entry.path().exists() {
            remaining.push(pid);
        }
    }
    remaining
}

/// The whitespace fields after `comm`, so field 0 is the state.
pub fn stat_fields(stat: &str) -> Option<Vec<&str>> {
    stat.rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace().collect())
}

fn kill_group(group: i32, signal: i32) {
    // SAFETY: signals a process group this harness created with its own session.
    unsafe { libc::killpg(group, signal) };
}

/// Stops a session leader and every descendant in its group, then proves none remain.
pub fn stop_group(child: &mut Child, timeout: Duration) -> Outcome<()> {
    let group = child.id() as i32;
    let deadline = Instant::now() + timeout;
    kill_group(group, libc::SIGTERM);
    if !wait_child(child, timeout) {
        kill_group(group, libc::SIGKILL);
        wait_child(child, timeout);
    }
    // A wrapper may exit before its children finish handling TERM and writing evidence.
    while !group_members(group).is_empty() && Instant::now() < deadline {
        sleep(Duration::from_millis(50));
    }
    kill_group(group, libc::SIGKILL);
    ensure_group_gone(group, timeout)
}

/// Proves a process group is empty, for leaders already reaped by their own wait.
fn ensure_group_gone(group: i32, timeout: Duration) -> Outcome<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = group_members(group);
        if remaining.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Failure::failed(format!(
                "owned process group survived cleanup: {remaining:?}"
            )));
        }
        sleep(Duration::from_millis(50));
    }
}

fn wait_child(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return true,
            Ok(None) if Instant::now() >= deadline => return false,
            Ok(None) => sleep(Duration::from_millis(20)),
        }
    }
}
