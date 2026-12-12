/// What kind of anticipated failure an `Expected` is; the server picks the status from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Request data the caller can correct.
    Invalid,
    /// The caller's authentication is missing, expired or revoked.
    Unauthorized,
    /// A caller or a host policy may not make this request.
    Forbidden,
    /// The resource the request names does not exist.
    NotFound,
    /// A request the current state of a resource refuses.
    Conflict,
    /// The caller, or every caller, made too many requests recently; retry later.
    TooMany,
    /// A service the host depends on, such as the VMM, a guest or a registry, failed.
    Upstream,
    /// A host resource is busy or missing right now; the request may succeed later.
    Unavailable,
}

/// An anticipated failure and its client-visible message.
#[derive(Debug)]
pub struct Expected {
    pub kind: Kind,
    message: String,
}

impl Expected {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// The kind of the first `Expected` in `error`'s chain, if any.
    pub fn kind_of(error: &anyhow::Error) -> Option<Kind> {
        error.downcast_ref::<Self>().map(|expected| expected.kind)
    }
}

impl std::fmt::Display for Expected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Expected {}

#[cfg(test)]
mod tests;
