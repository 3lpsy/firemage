use serde_json::Value;
use std::fmt;

/// How a failed case is recorded: incomplete coverage, a stop signal or an ordinary failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Failed,
    Timeout,
    Unsupported,
    Stopped(i32),
}

/// Evidence a failure carries into its record, as the Python exceptions carried attributes.
#[derive(Debug, Default)]
pub struct Evidence {
    pub samples: Option<Vec<Value>>,
    pub sample: Option<Value>,
    pub diagnostics: Option<Value>,
    pub attribution: Option<Value>,
    pub worker_memory: Option<Value>,
    pub retain_root: bool,
}

#[derive(Debug)]
pub struct Failure {
    pub kind: Kind,
    pub message: String,
    // Boxed so every `Outcome` stays small on the success path.
    pub evidence: Box<Evidence>,
}

pub type Outcome<T> = Result<T, Failure>;

impl Failure {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            evidence: Box::default(),
        }
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(Kind::Failed, message)
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(Kind::Unsupported, message)
    }
    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(Kind::Timeout, message)
    }
    pub fn is_stop(&self) -> bool {
        matches!(self.kind, Kind::Stopped(_))
    }
    /// Prefixes the record error the way the Python runner named exception types.
    pub fn label(&self) -> String {
        let name = match self.kind {
            Kind::Failed => "Error",
            Kind::Timeout => "TimeoutError",
            Kind::Unsupported => "Unsupported",
            Kind::Stopped(_) => "StopRequested",
        };
        format!("{name}: {}", self.message)
    }
    /// Appends the session's samples ahead of any already attached, as `Session.__exit__` did.
    pub fn with_samples(mut self, samples: &[Value]) -> Self {
        let mut all = self.evidence.samples.take().unwrap_or_default();
        all.extend_from_slice(samples);
        self.evidence.samples = Some(all);
        self
    }
    pub fn with_sample(mut self, sample: Value) -> Self {
        self.evidence.sample = Some(sample);
        self
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        match error.downcast::<Failure>() {
            Ok(failure) => failure,
            Err(error) => Self::failed(format!("{error:#}")),
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::failed(error.to_string())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Self::failed(error.to_string())
    }
}

impl std::error::Error for Failure {}

/// Early return with an ordinary failure, the equivalent of a Python `raise AssertionError`.
#[macro_export]
macro_rules! fail {
    ($($arg:tt)*) => { return Err($crate::error::Failure::failed(format!($($arg)*))) };
}
