use crate::{MASK, urls::URL_MASK};
use std::{borrow::Cow, ops::Range};

/// Serde messages that quote the rejected value right after the prefix.
const QUOTED_VALUES: [&str; 3] = [
    "invalid type: string ",
    "invalid value: string ",
    "unknown variant ",
];
/// `Bearer`/`Basic` values shorter than this are prose ("Basic auth"), not credentials.
const MIN_CREDENTIAL: usize = 16;

/// Masks credentials in free text: URL userinfo, query values and fragments, `Bearer`/`Basic`
/// credentials, `fm_<kind>_<hex>` tokens and serde-quoted values. Borrows when nothing matched.
pub fn scrub(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let next = match bytes[index] {
            b':' => url(bytes, index, &mut edits),
            b'b' | b'B' => credential(bytes, index, &mut edits),
            b'f' => token(bytes, index, &mut edits),
            b'i' | b'u' => quoted(bytes, index, &mut edits),
            _ => None,
        };
        index = next.unwrap_or(index + 1).max(index + 1);
    }
    if edits.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, mask) in edits {
        output.push_str(&text[copied..range.start]);
        output.push_str(mask);
        copied = range.end;
    }
    output.push_str(&text[copied..]);
    Cow::Owned(output)
}

/// Bytes that end a URL embedded in prose, quotes, JSON, Debug output or coloured text.
fn is_terminator(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || byte.is_ascii_control()
        || matches!(byte, b'"' | b'\'' | b')' | b'<' | b'>' | b'\\' | b'`')
}

/// Scans until `stop` or a terminator; returns the stopping index.
fn run(bytes: &[u8], mut index: usize, stop: &[u8]) -> usize {
    while index < bytes.len() && !is_terminator(bytes[index]) && !stop.contains(&bytes[index]) {
        index += 1;
    }
    index
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn url(bytes: &[u8], colon: usize, edits: &mut Vec<(Range<usize>, &str)>) -> Option<usize> {
    if !bytes[colon..].starts_with(b"://")
        || colon == 0
        || !bytes[colon - 1].is_ascii_alphanumeric()
    {
        return None;
    }
    let start = colon + 3;
    let mut index = run(bytes, start, b"/?#");
    if let Some(at) = bytes[start..index].iter().rposition(|byte| *byte == b'@') {
        edits.push((start..start + at, URL_MASK));
    }
    index = run(bytes, index, b"?#");
    if bytes.get(index) == Some(&b'?') {
        loop {
            let pair = index + 1;
            index = run(bytes, pair, b"&#");
            match bytes[pair..index].iter().position(|byte| *byte == b'=') {
                Some(equals) if pair + equals + 1 < index => {
                    edits.push((pair + equals + 1..index, URL_MASK));
                }
                Some(_) => {}
                None if pair < index => edits.push((pair..index, URL_MASK)),
                None => {}
            }
            if bytes.get(index) != Some(&b'&') {
                break;
            }
        }
    }
    if bytes.get(index) == Some(&b'#') {
        let fragment = index + 1;
        index = run(bytes, fragment, b"");
        if fragment < index {
            edits.push((fragment..index, URL_MASK));
        }
    }
    Some(index)
}

fn credential(bytes: &[u8], index: usize, edits: &mut Vec<(Range<usize>, &str)>) -> Option<usize> {
    if index > 0 && is_word(bytes[index - 1]) {
        return None;
    }
    let rest = &bytes[index..];
    let scheme = [&b"bearer "[..], b"basic "].into_iter().find(|scheme| {
        rest.len() >= scheme.len() && rest[..scheme.len()].eq_ignore_ascii_case(scheme)
    })?;
    let start = index + scheme.len();
    let mut end = start;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric()
            || matches!(bytes[end], b'-' | b'.' | b'_' | b'~' | b'+' | b'/'))
    {
        end += 1;
    }
    if end - start < MIN_CREDENTIAL {
        return None;
    }
    while bytes.get(end) == Some(&b'=') {
        end += 1;
    }
    edits.push((start..end, MASK));
    Some(end)
}

fn token(bytes: &[u8], index: usize, edits: &mut Vec<(Range<usize>, &str)>) -> Option<usize> {
    if !bytes[index..].starts_with(b"fm_") || index > 0 && is_word(bytes[index - 1]) {
        return None;
    }
    let kind = index + 3;
    let mut end = kind;
    while end < bytes.len() && bytes[end].is_ascii_lowercase() {
        end += 1;
    }
    if end == kind || bytes.get(end) != Some(&b'_') {
        return None;
    }
    let start = end + 1;
    end = start;
    while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
        end += 1;
    }
    if end - start < MIN_CREDENTIAL {
        return None;
    }
    edits.push((start..end, MASK));
    Some(end)
}

/// `invalid type: string "value"`: masks the quoted value, plain or JSON/Debug-escaped.
fn quoted(bytes: &[u8], index: usize, edits: &mut Vec<(Range<usize>, &str)>) -> Option<usize> {
    let prefix = QUOTED_VALUES
        .iter()
        .find(|prefix| bytes[index..].starts_with(prefix.as_bytes()))?;
    let open = index + prefix.len();
    let delimiter: &[u8] = match bytes.get(open..)? {
        [b'\\', b'"', ..] => b"\\\"",
        [b'"', ..] => b"\"",
        [b'`', ..] => b"`",
        _ => return None,
    };
    let start = open + delimiter.len();
    let mut end = start;
    while end < bytes.len() && !bytes[end..].starts_with(delimiter) {
        // A plain `"` value escapes its own quotes as `\"`.
        end += if delimiter == b"\"" && bytes[end] == b'\\' {
            2
        } else {
            1
        };
    }
    let end = end.min(bytes.len());
    edits.push((start..end, MASK));
    Some(end)
}
