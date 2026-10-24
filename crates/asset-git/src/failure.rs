use std::fmt;

// Only local categories cross the libgit2 callback boundary; remote text may contain secrets.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Failure {
    HostKey,
    PrivateKey,
    Authentication,
    HttpStatus(u16),
    Deadline,
    Authorization,
    TransferLimit,
}
impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HostKey => formatter.write_str("Git SSH host key verification failed"),
            Self::PrivateKey => formatter.write_str("invalid Git SSH private key or passphrase"),
            Self::Authentication => formatter.write_str("Git SSH authentication failed"),
            Self::HttpStatus(status) => write!(formatter, "Git server returned HTTP {status}"),
            Self::Deadline => formatter.write_str("Git fetch deadline exceeded"),
            Self::Authorization => formatter.write_str("Git fetch authorization check failed"),
            Self::TransferLimit => formatter.write_str("Git transfer exceeds asset size limit"),
        }
    }
}
impl std::error::Error for Failure {}

/// A local cause recorded beside the category, typed so that no remote text can enter it.
#[derive(Clone, Debug)]
pub(crate) enum Cause {
    Pack(String),
    Outbound(firemage_outbound::OutboundFailure),
    Transport(&'static str),
}
impl Cause {
    /// Pack validation reports Firemage's own checks of the received bytes, never the bytes.
    pub fn pack(error: &anyhow::Error) -> Self {
        Self::Pack(error.to_string())
    }
    /// Classifies a transport error by its type; the error's own text is dropped.
    pub fn transport(error: &anyhow::Error, is_https: bool) -> Self {
        if let Some(failure) = error.downcast_ref::<firemage_outbound::OutboundFailure>() {
            return Self::Outbound(*failure);
        }
        if !is_https {
            return Self::Transport(if error.downcast_ref::<russh::Error>().is_some() {
                "SSH session failed"
            } else {
                "SSH connection failed"
            });
        }
        let reqwest = error.downcast_ref::<reqwest::Error>();
        Self::Transport(if reqwest.is_some_and(reqwest::Error::is_timeout) {
            "HTTPS transfer timed out"
        } else if reqwest.is_some_and(|error| error.is_body() || error.is_decode()) {
            "HTTPS response body failed"
        } else if error
            .downcast_ref::<firemage_outbound::Unavailable>()
            .is_some()
            || firemage_outbound::is_unavailable(error)
        {
            "HTTPS connection failed"
        } else {
            "HTTPS transfer failed"
        })
    }
}
impl fmt::Display for Cause {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pack(reason) => write!(formatter, "pack validation: {reason}"),
            Self::Outbound(failure) => failure.fmt(formatter),
            Self::Transport(class) => formatter.write_str(class),
        }
    }
}

/// libgit2 messages can carry server-sent text, so only their class and code leave the crate.
pub(crate) fn libgit2(error: &git2::Error) -> anyhow::Error {
    anyhow::anyhow!("libgit2 class {:?}, code {:?}", error.class(), error.code())
}

/// Replaces any libgit2 error left in a checkout failure by its class and code.
pub(crate) fn without_libgit2_text(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<git2::Error>() {
        Some(git) => libgit2(git).context("Git checkout failed"),
        None => error,
    }
}
