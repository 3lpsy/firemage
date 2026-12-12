/// An `anyhow::Error` for request data the caller can correct (400).
#[macro_export]
macro_rules! invalid {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Invalid, format!($($message)+)))
    };
}

/// `anyhow::ensure!` for request validation: a failed condition returns `invalid!`.
#[macro_export]
macro_rules! ensure_valid {
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err($crate::invalid!($($message)+).into());
        }
    };
}

/// An `anyhow::Error` for missing, expired or revoked authentication (401).
#[macro_export]
macro_rules! unauthorized {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Unauthorized, format!($($message)+)))
    };
}

/// `anyhow::ensure!` for authentication: a failed condition returns `unauthorized!`.
#[macro_export]
macro_rules! ensure_authenticated {
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err($crate::unauthorized!($($message)+).into());
        }
    };
}

/// An `anyhow::Error` for a request the caller or host policy may not make (403).
#[macro_export]
macro_rules! forbidden {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Forbidden, format!($($message)+)))
    };
}

/// `anyhow::ensure!` for permission checks: a failed condition returns `forbidden!`.
#[macro_export]
macro_rules! ensure_permitted {
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err($crate::forbidden!($($message)+).into());
        }
    };
}

/// An `anyhow::Error` for a resource the request names that does not exist (404).
#[macro_export]
macro_rules! not_found {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::NotFound, format!($($message)+)))
    };
}

/// An `anyhow::Error` for a request the current state refuses (409).
#[macro_export]
macro_rules! conflict {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Conflict, format!($($message)+)))
    };
}

/// `anyhow::ensure!` for state preconditions: a failed condition returns `conflict!`.
#[macro_export]
macro_rules! ensure_state {
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err($crate::conflict!($($message)+).into());
        }
    };
}

/// An `anyhow::Error` for a rate limit the request ran into (429).
#[macro_export]
macro_rules! too_many {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::TooMany, format!($($message)+)))
    };
}

/// An `anyhow::Error` for a failed dependency such as the VMM, a guest or a registry (502).
#[macro_export]
macro_rules! upstream {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Upstream, format!($($message)+)))
    };
}

/// An `anyhow::Error` for a host resource that is busy or missing right now (503).
#[macro_export]
macro_rules! unavailable {
    ($($message:tt)+) => {
        $crate::anyhow::Error::from($crate::Expected::new($crate::Kind::Unavailable, format!($($message)+)))
    };
}
