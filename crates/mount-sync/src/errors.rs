use std::{error::Error, fmt, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointErrorKind {
    Changed,
    DirectoryNotEmpty,
}

#[derive(Debug)]
struct EndpointError {
    kind: EndpointErrorKind,
    message: String,
}

impl fmt::Display for EndpointError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl Error for EndpointError {}

#[derive(Debug)]
struct Context {
    message: String,
    error: io::Error,
}
impl fmt::Display for Context {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.message, self.error)
    }
}
impl Error for Context {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.error)
    }
}

fn bounded(message: impl fmt::Display) -> String {
    message.to_string().chars().take(512).collect()
}

pub fn endpoint_error(kind: EndpointErrorKind, message: impl fmt::Display) -> io::Error {
    io::Error::other(EndpointError {
        kind,
        message: bounded(message),
    })
}

pub fn changed(message: impl fmt::Display) -> io::Error {
    endpoint_error(EndpointErrorKind::Changed, message)
}

/// Context retains the original typed cause; retry decisions never inspect its prose.
pub fn endpoint_context(error: io::Error, message: impl fmt::Display) -> io::Error {
    io::Error::new(
        error.kind(),
        Context {
            message: bounded(message),
            error,
        },
    )
}

pub fn endpoint_error_kind(error: &io::Error) -> Option<EndpointErrorKind> {
    let mut current: &(dyn Error + 'static) = error;
    loop {
        if let Some(error) = current.downcast_ref::<EndpointError>() {
            return Some(error.kind);
        }
        current = if let Some(error) = current.downcast_ref::<io::Error>() {
            error.get_ref()?
        } else {
            current.source()?
        };
    }
}

pub fn is_changed(error: &io::Error) -> bool {
    endpoint_error_kind(error) == Some(EndpointErrorKind::Changed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkInterruption {
    Canceled,
    Yielded,
    BudgetExhausted,
}
impl fmt::Display for WorkInterruption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Canceled => "mount operation canceled",
            Self::Yielded => "mount pass yielded at a durable operation boundary",
            Self::BudgetExhausted => "mount pass deadline exceeded",
        })
    }
}
impl Error for WorkInterruption {}
pub fn work_interruption(kind: WorkInterruption) -> io::Error {
    // Read/write adapters retry Interrupted automatically; this interruption must escape them.
    io::Error::new(
        if kind == WorkInterruption::BudgetExhausted {
            io::ErrorKind::TimedOut
        } else {
            io::ErrorKind::Other
        },
        kind,
    )
}
pub fn work_interruption_kind(error: &io::Error) -> Option<WorkInterruption> {
    let mut current: &(dyn Error + 'static) = error;
    loop {
        if let Some(kind) = current.downcast_ref::<WorkInterruption>() {
            return Some(*kind);
        }
        current = if let Some(error) = current.downcast_ref::<io::Error>() {
            error.get_ref()?
        } else {
            current.source()?
        };
    }
}

pub(crate) fn is_resumable_interruption(error: &io::Error) -> bool {
    matches!(
        work_interruption_kind(error),
        Some(WorkInterruption::Yielded | WorkInterruption::BudgetExhausted)
    )
}
