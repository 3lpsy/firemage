use hyper::header::HeaderMap;

pub(crate) fn clean_headers(headers: &mut HeaderMap) {
    clean_response_headers(headers, false);
}

pub(crate) fn clean_response_headers(headers: &mut HeaderMap, is_head: bool) {
    let nominated: Vec<String> = headers
        .get_all("connection")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|v| v.split(',').map(|s| s.trim().to_owned()))
        .collect();
    for name in nominated {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    let is_valid_length = headers.get("content-length").is_some_and(|value| {
        !value.as_bytes().is_empty()
            && value.as_bytes().iter().all(u8::is_ascii_digit)
            && value.to_str().is_ok_and(|text| text.parse::<u64>().is_ok())
            && headers
                .get_all("content-length")
                .iter()
                .all(|other| other == value)
    });
    if !is_head || !is_valid_length {
        headers.remove("content-length");
    }
}
