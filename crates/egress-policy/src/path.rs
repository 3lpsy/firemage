use anyhow::Result;

/// The form a request path is matched and forwarded in: unreserved escapes decoded, other
/// escapes upper-cased, empty segments dropped. Ambiguous spellings are rejected, and an
/// escaped `/` stays escaped between parts that are neither empty nor dot segments.
pub fn canonical_path(raw: &str) -> Result<String> {
    firemage_errors::ensure_valid!(raw.starts_with('/'), "request path must start with /");
    firemage_errors::ensure_valid!(raw.len() <= 8192, "request path too long");
    let mut path = String::with_capacity(raw.len());
    for segment in raw.split('/').filter(|segment| !segment.is_empty()) {
        let segment = canonical_segment(segment)?;
        // Upstreams that decode %2F split here too, so no part may traverse or vanish.
        firemage_errors::ensure_valid!(
            segment
                .split("%2F")
                .all(|part| !part.is_empty() && part != "." && part != ".."),
            "empty or dot segments are not allowed in request paths"
        );
        path.push('/');
        path.push_str(&segment);
    }
    if path.is_empty() || raw.ends_with('/') {
        path.push('/');
    }
    Ok(path)
}

fn canonical_segment(segment: &str) -> Result<String> {
    let bytes = segment.as_bytes();
    let mut out = String::with_capacity(segment.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        firemage_errors::ensure_valid!(
            byte.is_ascii_graphic() && !matches!(byte, b'\\' | b';' | b'#' | b'?'),
            "ambiguous request path character"
        );
        if byte != b'%' {
            out.push(byte as char);
            index += 1;
            continue;
        }
        let decoded = bytes
            .get(index + 1..index + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .ok_or_else(|| firemage_errors::invalid!("invalid percent escape in request path"))?;
        match decoded {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(decoded as char)
            }
            // Escaped backslashes, escapes and control bytes read differently across servers.
            b'\\' | b'%' | 0..=31 | 127 => {
                return Err(firemage_errors::invalid!("ambiguous request path escape"));
            }
            _ => out.push_str(&format!("%{decoded:02X}")),
        }
        index += 3;
    }
    Ok(out)
}

/// Prefix match on segment boundaries: `/a` matches `/a` and `/a/b` but not `/ab`.
pub fn is_path_prefix_match(prefix: &str, path: &str, ignore_case: bool) -> bool {
    is_prefix_match(prefix.as_bytes(), path.as_bytes(), ignore_case)
}

fn is_prefix_match(prefix: &[u8], path: &[u8], ignore_case: bool) -> bool {
    let Some(head) = path.get(..prefix.len()) else {
        return false;
    };
    let same = if ignore_case {
        head.eq_ignore_ascii_case(prefix)
    } else {
        head == prefix
    };
    same && (prefix.ends_with(b"/") || matches!(path.get(prefix.len()), None | Some(b'/')))
}

/// Denies cover the decoded spelling used by upstream file servers and routers too, escaped
/// slashes included; `canonical_path` keeps that spelling free of empty and dot segments.
pub(crate) fn is_denied_path_prefix_match(prefix: &str, path: &str) -> bool {
    if is_path_prefix_match(prefix, path, true) {
        return true;
    }
    if !path.contains('%') {
        return false;
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let Some(high) = bytes.next().and_then(|byte| (byte as char).to_digit(16)) else {
                return false;
            };
            let Some(low) = bytes.next().and_then(|byte| (byte as char).to_digit(16)) else {
                return false;
            };
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    is_prefix_match(prefix.as_bytes(), &decoded, true)
}
