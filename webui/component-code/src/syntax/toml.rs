use super::token::{Class, Spans};

/// A line may continue a multi-line basic (`"""`) or literal (`'''`) string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum State {
    #[default]
    Normal,
    Basic,
    Literal,
}

pub(crate) fn line(text: &str, state: &mut State, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let mut offset = 0;
    // Keys start a line or follow `{` or `,`; a candidate only counts when `=` follows it.
    let mut expect_key = false;
    if let Some(quote) = multiline_quote(*state) {
        let (end, closed) = multiline_close(bytes, 0, quote);
        spans.push(end, Class::String);
        if !closed {
            return;
        }
        *state = State::Normal;
        offset = end;
    } else {
        offset = skip_space(bytes, offset);
        spans.push(offset, Class::Plain);
        if bytes.get(offset) == Some(&b'[') {
            let close = if bytes.get(offset + 1) == Some(&b'[') {
                "]]"
            } else {
                "]"
            };
            offset = text[offset..]
                .find(close)
                .map_or(bytes.len(), |index| offset + index + close.len());
            spans.push(offset, Class::Section);
        } else {
            expect_key = true;
        }
    }
    while offset < bytes.len() {
        if expect_key {
            offset = skip_space(bytes, offset);
            spans.push(offset, Class::Plain);
            if let Some(end) = key_end(text, offset) {
                spans.push(end, Class::Key);
                offset = end;
            }
            expect_key = false;
            if offset == bytes.len() {
                break;
            }
        }
        let start = offset;
        let byte = bytes[offset];
        let class = match byte {
            b' ' | b'\t' | b'\r' => {
                offset = skip_space(bytes, offset);
                Class::Plain
            }
            b'#' => {
                offset = bytes.len();
                Class::Comment
            }
            b'"' | b'\''
                if text[offset..].starts_with(if byte == b'"' { "\"\"\"" } else { "'''" }) =>
            {
                let (end, closed) = multiline_close(bytes, offset + 3, byte);
                if !closed {
                    *state = if byte == b'"' {
                        State::Basic
                    } else {
                        State::Literal
                    };
                }
                offset = end;
                Class::String
            }
            b'"' | b'\'' => {
                offset = string_end(bytes, offset + 1, byte);
                Class::String
            }
            b'{' | b',' => {
                offset += 1;
                expect_key = true;
                Class::Plain
            }
            b'+' | b'-' | b'0'..=b'9' => {
                offset = value_end(bytes, offset + 1);
                Class::Number
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                offset = value_end(bytes, offset + 1);
                match &text[start..offset] {
                    "true" | "false" => Class::Keyword,
                    "inf" | "nan" => Class::Number,
                    _ => Class::Plain,
                }
            }
            _ => {
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
                Class::Plain
            }
        };
        spans.push(offset, class);
    }
}

fn multiline_quote(state: State) -> Option<u8> {
    match state {
        State::Normal => None,
        State::Basic => Some(b'"'),
        State::Literal => Some(b'\''),
    }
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

// The closing triple quote also takes up to two quotes the content ends with.
fn multiline_close(bytes: &[u8], mut offset: usize, quote: u8) -> (usize, bool) {
    while offset < bytes.len() {
        if quote == b'"' && bytes[offset] == b'\\' {
            offset += 2;
            continue;
        }
        if bytes[offset..].starts_with(&[quote; 3]) {
            let mut end = offset + 3;
            while end < offset + 5 && bytes.get(end) == Some(&quote) {
                end += 1;
            }
            return (end, true);
        }
        offset += 1;
    }
    (bytes.len(), false)
}

fn string_end(bytes: &[u8], mut offset: usize, quote: u8) -> usize {
    while offset < bytes.len() {
        if bytes[offset] == quote {
            return offset + 1;
        }
        offset += if quote == b'"' && bytes[offset] == b'\\' {
            2
        } else {
            1
        };
    }
    bytes.len()
}

// Numbers, dates, times and bare words share one character set.
fn value_end(bytes: &[u8], mut offset: usize) -> usize {
    while bytes
        .get(offset)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"_.:+-".contains(byte))
    {
        offset += 1;
    }
    offset
}

// A bare or quoted dotted key followed by `=`; returns the end of the key itself.
fn key_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut offset = start;
    let mut end;
    loop {
        offset = skip_space(bytes, offset);
        end = match bytes.get(offset)? {
            quote @ (b'"' | b'\'') => {
                let close = string_end(bytes, offset + 1, *quote);
                (bytes.get(close - 1) == Some(quote) && close > offset + 1).then_some(close)?
            }
            byte if byte.is_ascii_alphanumeric() || b"_-".contains(byte) => {
                let mut index = offset;
                while bytes
                    .get(index)
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(byte))
                {
                    index += 1;
                }
                index
            }
            _ => return None,
        };
        offset = skip_space(bytes, end);
        match bytes.get(offset) {
            Some(b'.') => offset += 1,
            Some(b'=') => return Some(end),
            _ => return None,
        }
    }
}

#[cfg(test)]
#[path = "../tests/toml_tests.rs"]
mod tests;
