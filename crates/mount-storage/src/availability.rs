use std::{error::Error, fmt};

/// A disconnected source can reconnect without relaxing storage authorization.
#[derive(Debug)]
pub struct SourceUnavailable;
impl fmt::Display for SourceUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("mount source is unavailable")
    }
}

#[cfg(test)]
mod tests;
impl Error for SourceUnavailable {}

pub(crate) fn request_error(error: anyhow::Error) -> anyhow::Error {
    if error
        .downcast_ref::<firemage_outbound::Unavailable>()
        .is_some()
    {
        SourceUnavailable.into()
    } else {
        firemage_errors::upstream!("object storage request failed")
    }
}
