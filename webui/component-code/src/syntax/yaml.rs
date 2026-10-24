use super::token::{Class, Spans};

/// A block scalar (`|`, `>`) continues on blank lines and on lines indented past the line that
/// opened it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum State {
    #[default]
    Normal,
    Block(usize),
}

pub(crate) fn line(text: &str, state: &mut State, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let indent = skip_space(bytes, 0);
    if let State::Block(parent) = *state {
        if indent == bytes.len() || indent > parent {
            spans.push(bytes.len(), Class::String);
            return;
        }
        *state = State::Normal;
    }
    let mut offset = indent;
    spans.push(offset, Class::Plain);
    if indent == 0 && is_marker(text) {
        spans.push(3, Class::Section);
        offset = 3;
    } else if indent == 0 && text.starts_with('%') {
        spans.push(bytes.len(), Class::Keyword);
        return;
    }
    // Keys start a line, follow a list dash, or follow `{` and `,` inside flow collections.
    let mut expect_key = true;
    let mut depth = 0usize;
    while offset < bytes.len() {
        let start = offset;
        let byte = bytes[offset];
        if matches!(byte, b' ' | b'\t' | b'\r') {
            offset = skip_space(bytes, offset);
            spans.push(offset, Class::Plain);
            continue;
        }
        if byte == b'#' && (start == 0 || bytes[start - 1].is_ascii_whitespace()) {
            spans.push(bytes.len(), Class::Comment);
            return;
        }
        if expect_key {
            if byte == b'-' && is_separated(bytes, offset + 1) {
                spans.push(offset + 1, Class::Operator);
                offset += 1;
                continue;
            }
            expect_key = false;
            if let Some(end) = key_end(bytes, offset, depth > 0) {
                spans.push(end, Class::Key);
                offset = end;
                continue;
            }
        }
        let class = match byte {
            b'|' | b'>' if depth == 0 && block_indicator_end(bytes, offset).is_some() => {
                offset = block_indicator_end(bytes, offset).unwrap_or(bytes.len());
                *state = State::Block(indent);
                Class::Operator
            }
            b'"' | b'\'' => {
                offset = string_end(bytes, offset + 1, byte);
                Class::String
            }
            b'&' | b'*' | b'!' => {
                offset = word_end(bytes, offset + 1);
                if byte == b'!' {
                    Class::Keyword
                } else {
                    Class::Variable
                }
            }
            b':' => {
                offset += 1;
                Class::Plain
            }
            b'[' | b'{' | b',' | b']' | b'}' => {
                offset += 1;
                match byte {
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                expect_key = matches!(byte, b'{' | b',');
                Class::Plain
            }
            _ => {
                offset = scalar_end(bytes, offset, depth > 0);
                scalar_class(&text[start..offset])
            }
        };
        spans.push(offset, class);
    }
}

fn is_marker(text: &str) -> bool {
    (text.starts_with("---") || text.starts_with("..."))
        && text.as_bytes().get(3).is_none_or(u8::is_ascii_whitespace)
}

fn is_separated(bytes: &[u8], offset: usize) -> bool {
    bytes.get(offset).is_none_or(u8::is_ascii_whitespace)
}

fn skip_space(bytes: &[u8], mut offset: usize) -> usize {
    while bytes
        .get(offset)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    {
        offset += 1;
    }
    offset
}

// `|` or `>` with optional chomping and indent indicators, then a separator.
fn block_indicator_end(bytes: &[u8], offset: usize) -> Option<usize> {
    let mut end = offset + 1;
    while bytes
        .get(end)
        .is_some_and(|byte| matches!(byte, b'+' | b'-' | b'1'..=b'9'))
    {
        end += 1;
    }
    is_separated(bytes, end).then_some(end)
}

// Double quotes take backslash escapes; single quotes escape themselves by doubling.
fn string_end(bytes: &[u8], mut offset: usize, quote: u8) -> usize {
    while offset < bytes.len() {
        match bytes[offset] {
            b'\\' if quote == b'"' => offset += 2,
            byte if byte == quote => {
                if quote == b'\'' && bytes.get(offset + 1) == Some(&b'\'') {
                    offset += 2;
                } else {
                    return offset + 1;
                }
            }
            _ => offset += 1,
        }
    }
    bytes.len()
}

fn word_end(bytes: &[u8], mut offset: usize) -> usize {
    while bytes
        .get(offset)
        .is_some_and(|byte| !byte.is_ascii_whitespace() && !b",[]{}".contains(byte))
    {
        offset += 1;
    }
    offset
}

// A plain scalar takes at least its first byte and ends before ` #`, at `: ` and, inside flow
// collections, at a flow indicator. Every stop is an ASCII byte, so ends are char boundaries.
fn scalar_end(bytes: &[u8], start: usize, flow: bool) -> usize {
    let mut offset = start + 1;
    while offset < bytes.len() {
        let byte = bytes[offset];
        if (byte == b'#' && bytes[offset - 1].is_ascii_whitespace())
            || (byte == b':' && is_separated(bytes, offset + 1))
            || (flow && b",[]{}".contains(&byte))
        {
            break;
        }
        offset += 1;
    }
    while offset > start + 1 && bytes[offset - 1].is_ascii_whitespace() {
        offset -= 1;
    }
    offset
}

// A quoted or plain key followed by `:` and a separator; returns the end of the key itself.
fn key_end(bytes: &[u8], start: usize, flow: bool) -> Option<usize> {
    let end = match bytes[start] {
        quote @ (b'"' | b'\'') => string_end(bytes, start + 1, quote),
        byte if b"|>[]{},&*!%@`:".contains(&byte) => return None,
        _ => scalar_end(bytes, start, flow),
    };
    let colon = skip_space(bytes, end);
    (end > start && bytes.get(colon) == Some(&b':') && is_separated(bytes, colon + 1))
        .then_some(end)
}

fn scalar_class(scalar: &str) -> Class {
    match scalar {
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" | "null" | "Null" | "NULL" | "~"
        | "yes" | "no" | "on" | "off" => Class::Keyword,
        _ if is_number(scalar) => Class::Number,
        _ => Class::Plain,
    }
}

fn is_number(scalar: &str) -> bool {
    let unsigned = scalar.trim_start_matches(['-', '+']);
    if matches!(unsigned.to_ascii_lowercase().as_str(), ".inf" | ".nan") {
        return true;
    }
    if let Some(digits) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0o"))
    {
        return !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    }
    unsigned
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_digit() || byte == b'.')
        && unsigned.replace('_', "").parse::<f64>().is_ok()
}

#[cfg(test)]
#[path = "../tests/yaml_tests.rs"]
mod tests;
