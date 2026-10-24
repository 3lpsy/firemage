use url::Url;

/// URL-safe marker: `<` and `>` would be percent-encoded inside a URL.
pub(crate) const URL_MASK: &str = "***";

/// The URL with userinfo, every query value and the fragment masked; query keys stay so
/// the URL is still recognizable (`?X-Amz-Signature=***`).
pub fn redact_url(url: &Url) -> String {
    let mut safe = url.clone();
    if !url.username().is_empty() {
        let _ = safe.set_username(URL_MASK);
    }
    if url.password().is_some() {
        let _ = safe.set_password(Some(URL_MASK));
    }
    if let Some(query) = url.query().filter(|query| !query.is_empty()) {
        let masked: Vec<String> = query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((key, _)) => format!("{key}={URL_MASK}"),
                // A bare item may itself be the credential.
                None if pair.is_empty() => String::new(),
                None => URL_MASK.to_owned(),
            })
            .collect();
        safe.set_query(Some(&masked.join("&")));
    }
    if url.fragment().is_some() {
        safe.set_fragment(Some(URL_MASK));
    }
    safe.to_string()
}

/// `redact_url` for a string; text that does not parse as a URL is scrubbed instead.
pub fn redact_url_str(value: &str) -> String {
    match Url::parse(value) {
        Ok(url) => redact_url(&url),
        Err(_) => crate::scrub(value).into_owned(),
    }
}
