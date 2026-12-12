use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;

pub const ADDRESS_SPACE: u64 = 2 * 1024 * 1024 * 1024;
const LIMITS: [(&str, &str, &str); 3] = [
    ("Max address space", "address_space_bytes", "bytes"),
    ("Max open files", "open_files", "files"),
    ("Max core file size", "core_bytes", "bytes"),
];

/// The confinement every writer must carry: address space, descriptors, no core, no_new_privs and seccomp filter mode.
pub fn policy_expected() -> [(&'static str, Value); 5] {
    [
        ("address_space_bytes", json!([ADDRESS_SPACE, ADDRESS_SPACE])),
        ("open_files", json!([128, 128])),
        ("core_bytes", json!([0, 0])),
        ("no_new_privs", json!(1)),
        ("seccomp", json!(2)),
    ]
}

/// A vanished process is evidence of its own kind; anything else unreadable is a malformed observation.
#[derive(Debug)]
pub enum ProcError {
    Gone,
    Invalid(String),
}

impl From<std::io::Error> for ProcError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
        {
            return Self::Gone;
        }
        Self::Invalid(error.to_string())
    }
}

impl ProcError {
    pub fn message(&self) -> String {
        match self {
            Self::Gone => "process exited while it was read".into(),
            Self::Invalid(message) => message.clone(),
        }
    }
}

fn invalid(message: &str) -> ProcError {
    ProcError::Invalid(message.into())
}

/// The fields of `/proc/<pid>/stat` the writer evidence needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub pid: i32,
    pub start: u64,
    pub state: String,
    pub rss: u64,
    pub vsize: u64,
    pub threads: u64,
}

/// Kernel high-water marks from `status`, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peaks {
    pub rss_bytes: u64,
    pub virtual_bytes: u64,
}

/// A proc filesystem at a configurable root, so tests can stand in synthetic processes.
pub struct ProcFs {
    root: PathBuf,
    page_size: u64,
}

impl ProcFs {
    pub fn new(root: impl Into<PathBuf>, page_size: u64) -> Self {
        Self {
            root: root.into(),
            page_size,
        }
    }

    /// One proc file, refused above 64 KiB so a hostile process cannot inflate the evidence.
    pub fn read(&self, pid: i32, name: &str) -> Result<Vec<u8>, ProcError> {
        let mut value = Vec::new();
        fs::File::open(self.root.join(pid.to_string()).join(name))?
            .take(65537)
            .read_to_end(&mut value)?;
        if value.len() > 65536 {
            return Err(invalid("worker process evidence exceeds 64 KiB"));
        }
        Ok(value)
    }

    fn text(&self, pid: i32, name: &str) -> Result<String, ProcError> {
        String::from_utf8(self.read(pid, name)?)
            .map_err(|_| invalid("worker process evidence is not UTF-8"))
    }

    pub fn stat(&self, pid: i32) -> Result<Stat, ProcError> {
        let text = self.text(pid, "stat")?;
        let fields: Vec<&str> = text
            .rsplit_once(')')
            .ok_or_else(|| invalid("malformed worker stat"))?
            .1
            .split_whitespace()
            .collect();
        let number = |index: usize| -> Result<u64, ProcError> {
            fields
                .get(index)
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| invalid("malformed worker stat"))
        };
        Ok(Stat {
            pid,
            start: number(19)?,
            state: fields
                .first()
                .ok_or_else(|| invalid("malformed worker stat"))?
                .to_string(),
            rss: number(21)? * self.page_size,
            vsize: number(20)?,
            threads: number(17)?,
        })
    }

    /// Whether the process is exactly the confined writer the probe launches.
    pub fn is_writer(&self, pid: i32) -> Result<bool, ProcError> {
        let command = self.read(pid, "cmdline")?;
        let parts: Vec<&[u8]> = command.split(|byte| *byte == 0).collect();
        Ok(parts == [&b"/worker"[..], b"--internal-mount-worker", b""])
    }

    /// Kernel peaks always, and the confinement policy once the writer has finished exec setup.
    pub fn policy_and_peaks(
        &self,
        pid: i32,
        require_policy: bool,
    ) -> Result<(Option<Value>, Peaks), ProcError> {
        let status = self.text(pid, "status")?;
        let mut fields = BTreeMap::new();
        for line in status.lines() {
            let (key, value) = line
                .split_once(':')
                .ok_or_else(|| invalid("malformed worker status"))?;
            fields.insert(key, value);
        }
        let field = |name: &str| {
            fields
                .get(name)
                .copied()
                .ok_or_else(|| invalid(&format!("missing worker status field: {name}")))
        };
        let kilobytes = |name: &str| -> Result<u64, ProcError> {
            let parts: Vec<&str> = field(name)?.split_whitespace().collect();
            match parts.as_slice() {
                [number, "kB"] => number
                    .parse::<u64>()
                    .map(|value| value * 1024)
                    .map_err(|_| invalid("invalid worker memory value")),
                [_, _] => Err(invalid("invalid worker memory unit")),
                _ => Err(invalid("invalid worker memory value")),
            }
        };
        let peaks = Peaks {
            virtual_bytes: kilobytes("VmPeak")?,
            rss_bytes: kilobytes("VmHWM")?,
        };
        if !require_policy {
            return Ok((None, peaks));
        }
        let integer = |text: &str| {
            text.trim()
                .parse::<u64>()
                .map_err(|_| invalid("invalid worker status number"))
        };
        let uid = integer(
            field("Uid")?
                .split_whitespace()
                .nth(1)
                .ok_or_else(|| invalid("invalid worker uid"))?,
        )?;
        let mut policy = json!({"uid": uid, "no_new_privs": integer(field("NoNewPrivs")?)?, "seccomp": integer(field("Seccomp")?)?});
        let limits = self.text(pid, "limits")?;
        for (name, key, unit) in LIMITS {
            let values = limits.lines().find_map(|line| limit(line, name, unit));
            let (soft, hard) =
                values.ok_or_else(|| invalid(&format!("missing worker resource limit: {name}")))?;
            policy[key] = json!([soft, hard]);
        }
        if uid == 0
            || policy_expected()
                .iter()
                .any(|(key, value)| &policy[*key] != value)
        {
            return Err(invalid(
                "worker confinement differs from the required policy",
            ));
        }
        Ok((Some(policy), peaks))
    }
}

/// `^<name>\s+(\d+)\s+(\d+)\s+<unit>\s*$`, the soft and hard values of one limits row.
fn limit(line: &str, name: &str, unit: &str) -> Option<(u64, u64)> {
    let rest = line.strip_prefix(name)?;
    if !rest.starts_with(|character: char| character.is_whitespace()) {
        return None;
    }
    let parts: Vec<&str> = rest.split_whitespace().collect();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match parts.as_slice() {
        [soft, hard, found] if *found == unit && digits(soft) && digits(hard) => {
            Some((soft.parse().ok()?, hard.parse().ok()?))
        }
        _ => None,
    }
}
