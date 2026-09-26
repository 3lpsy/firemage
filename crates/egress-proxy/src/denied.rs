/// A policy denial, as opposed to an upstream or transport failure.
#[derive(Debug)]
pub(crate) struct Denied(pub &'static str);
impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Denied {}

macro_rules! ensure_allowed {
    ($condition:expr, $message:literal) => {
        if !$condition {
            return Err($crate::denied::Denied($message).into());
        }
    };
}
pub(crate) use ensure_allowed;
