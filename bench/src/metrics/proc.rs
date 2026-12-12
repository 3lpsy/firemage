#![allow(unsafe_code)]
use crate::control::stat_fields;
use std::collections::BTreeMap;
use std::fs;

/// One sampled process: identity, cumulative CPU, memory, threads and optional I/O counters.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessRecord {
    pub pid: i32,
    pub parent: i32,
    pub start: u64,
    pub state: String,
    pub cpu_ns: u64,
    pub rss: u64,
    pub vsize: u64,
    pub threads: u64,
    pub io: Option<BTreeMap<String, u64>>,
}

fn sysconf(name: libc::c_int) -> u64 {
    // SAFETY: sysconf has no preconditions.
    unsafe { libc::sysconf(name) as u64 }
}

pub fn page_size() -> u64 {
    sysconf(libc::_SC_PAGESIZE)
}

/// Reads `/proc/<pid>/stat` and `io`; a vanished or unreadable process is `None`.
pub fn process_record(pid: i32) -> Option<ProcessRecord> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields = stat_fields(&stat)?;
    let number = |index: usize| {
        fields
            .get(index)
            .and_then(|value| value.parse::<u64>().ok())
    };
    let ticks = sysconf(libc::_SC_CLK_TCK).max(1);
    let io = fs::read_to_string(format!("/proc/{pid}/io"))
        .ok()
        .map(|text| {
            text.lines()
                .filter_map(|line| line.split_once(':'))
                .filter_map(|(name, value)| Some((name.to_owned(), value.trim().parse().ok()?)))
                .collect()
        });
    Some(ProcessRecord {
        pid,
        parent: fields.get(1)?.parse().ok()?,
        start: number(19)?,
        state: fields.first()?.to_string(),
        cpu_ns: (number(11)? + number(12)?) * 1_000_000_000 / ticks,
        rss: number(21)? * page_size(),
        vsize: number(20)?,
        threads: number(17)?,
        io,
    })
}

/// Direct children of every thread of `pid`.
pub fn descendants(pid: i32) -> Vec<i32> {
    let mut children = Vec::new();
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else {
        return children;
    };
    for task in tasks.flatten() {
        if let Ok(text) = fs::read_to_string(task.path().join("children")) {
            children.extend(
                text.split_whitespace()
                    .filter_map(|value| value.parse::<i32>().ok()),
            );
        }
    }
    children.sort_unstable();
    children.dedup();
    children
}

/// Every process in the trees rooted at `roots`.
pub fn owned_tree(roots: &[i32]) -> Vec<i32> {
    let mut owned = Vec::new();
    let mut pending = roots.to_vec();
    while let Some(pid) = pending.pop() {
        if !owned.contains(&pid) {
            owned.push(pid);
            pending.extend(descendants(pid));
        }
    }
    owned
}

/// The role a child is accounted under, by its command line or its parent's role.
pub fn child_role(pid: i32, inherited: &str) -> String {
    let Ok(command) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return "descendant".into();
    };
    let contains = |needle: &[u8]| command.windows(needle.len()).any(|window| window == needle);
    if contains(b"--internal-mount-worker") {
        return "worker".into();
    }
    let program = command.split(|byte| *byte == 0).next().unwrap_or_default();
    if program.windows(11).any(|window| window == b"firecracker") {
        return "guest-vmm".into();
    }
    if contains(b"--endpoint") {
        return "endpoint".into();
    }
    if matches!(inherited, "probe" | "coordinator" | "daemon") {
        "descendant".into()
    } else {
        inherited.into()
    }
}
