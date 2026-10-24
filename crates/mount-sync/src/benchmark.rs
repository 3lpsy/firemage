//! Explicitly installed boundary observation for a separate instrumented benchmark binary.
use serde::Serialize;
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub const POINTS: &[&str] = &[
    "plan-durable",
    "staged-object-durable",
    "mutation-before-ack",
    "batch-before-ack",
    "accepted-progress-durable",
    "baseline-durable",
    "lost-ack",
    "scan-read-replace",
    "watch-overflow-observed",
];

struct Observer {
    stream: UnixStream,
    point: String,
    occurrence: u64,
    observed: AtomicU64,
    timeout: Duration,
}

static OBSERVER: OnceLock<Observer> = OnceLock::new();

/// The benchmark driver supplies a dedicated, already connected controller socket.
pub fn install(
    stream: UnixStream,
    point: &str,
    occurrence: u64,
    timeout: Duration,
) -> io::Result<()> {
    if !POINTS.contains(&point)
        || !(1..=1_000_000).contains(&occurrence)
        || timeout.is_zero()
        || timeout > Duration::from_secs(30)
    {
        return Err(io::Error::other("invalid benchmark fault observer"));
    }
    stream.peer_addr()?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    OBSERVER
        .set(Observer {
            stream,
            point: point.into(),
            occurrence,
            observed: AtomicU64::new(0),
            timeout,
        })
        .map_err(|_| io::Error::other("benchmark fault observer already installed"))
}

#[derive(Serialize)]
struct Event<'a> {
    point: &'a str,
    pid: u32,
    occurrence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_hex: Option<String>,
    path_truncated: bool,
}

/// Each observer pauses once; controller failure ends only the instrumented process.
pub fn checkpoint(point: &'static str, path: Option<&[u8]>) {
    let Some(observer) = OBSERVER.get().filter(|observer| observer.point == point) else {
        return;
    };
    let occurrence = observer.observed.fetch_add(1, Ordering::Relaxed) + 1;
    if occurrence != observer.occurrence {
        return;
    }
    if let Err(error) = observer.exchange(point, occurrence, path) {
        eprintln!("benchmark fault observer failed at {point}: {error}");
        std::process::exit(125);
    }
}

impl Observer {
    fn exchange(&self, point: &str, occurrence: u64, path: Option<&[u8]>) -> io::Result<()> {
        let deadline = Instant::now() + self.timeout;
        let event = Event {
            point,
            pid: std::process::id(),
            occurrence,
            path_hex: path.map(|path| hex::encode(&path[..path.len().min(1024)])),
            path_truncated: path.is_some_and(|path| path.len() > 1024),
        };
        let mut encoded = serde_json::to_vec(&event).map_err(io::Error::other)?;
        encoded.push(b'\n');
        let mut remaining = encoded.as_slice();
        let mut stream = &self.stream;
        while !remaining.is_empty() {
            stream.set_write_timeout(Some(budget(deadline)?))?;
            match stream.write(remaining) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(written) => remaining = &remaining[written..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        loop {
            stream.set_read_timeout(Some(budget(deadline)?))?;
            let mut response = [0];
            match stream.read(&mut response) {
                Ok(1) if response[0] == b'C' => return Ok(()),
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => return Err(io::Error::other("invalid benchmark fault acknowledgment")),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

fn budget(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

#[cfg(test)]
#[path = "tests/benchmark_tests.rs"]
mod tests;
