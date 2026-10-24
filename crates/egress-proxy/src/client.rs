use crate::denied::Denied;
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::header::{HeaderMap, PROXY_AUTHORIZATION};

/// An intercepted CONNECT tunnel: its authority and the client label its requests inherit.
#[derive(Clone)]
pub(crate) struct Intercepted {
    pub authority: (String, u16),
    pub client: Option<String>,
}

/// The client label a guest names as its proxy URL username (`http://claude@gateway:3128`).
/// No header or an empty username is unlabelled; malformed values and invalid labels are denied.
pub(crate) fn label(headers: &HeaderMap) -> Result<Option<String>, Denied> {
    let invalid = || Denied("invalid proxy client label");
    let mut values = headers.get_all(PROXY_AUTHORIZATION).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(invalid());
    }
    let (scheme, encoded) = value
        .to_str()
        .ok()
        .and_then(|value| value.trim().split_once(' '))
        .ok_or_else(invalid)?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return Err(invalid());
    }
    let decoded = STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(invalid)?;
    let (user, _password) = decoded.split_once(':').ok_or_else(invalid)?;
    match user {
        "" => Ok(None),
        user if firemage_egress_policy::is_client_label(user) => Ok(Some(user.to_owned())),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
#[path = "tests/client_tests.rs"]
mod tests;
