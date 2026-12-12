/// `anyhow::ensure!` for handlers: a failed condition is invalid request data, a 400.
#[macro_export]
macro_rules! ensure { ($condition:expr, $($message:tt)*) => { if !$condition { return Err($crate::errors::invalid!($($message)*).into()); } }; }
