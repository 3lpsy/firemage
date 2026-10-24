use super::token::{Class, Spans};

// JSON strings cannot span lines, so every line starts fresh; a string before `:` is a key.
pub(crate) fn line(text: &str, _: &mut (), spans: &mut Spans) {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while offset < bytes.len() {
        let start = offset;
        let class = match bytes[offset] {
            b'"' => {
                offset = string_end(bytes, offset + 1);
                let mut next = offset;
                while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                    next += 1;
                }
                if bytes.get(next) == Some(&b':') {
                    Class::Key
                } else {
                    Class::String
                }
            }
            b'-' | b'0'..=b'9' => {
                offset = word_end(bytes, offset + 1);
                Class::Number
            }
            byte if byte.is_ascii_alphabetic() => {
                offset = word_end(bytes, offset + 1);
                match &text[start..offset] {
                    "true" | "false" | "null" => Class::Keyword,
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

fn string_end(bytes: &[u8], mut offset: usize) -> usize {
    while offset < bytes.len() {
        match bytes[offset] {
            b'"' => return offset + 1,
            b'\\' => offset += 2,
            _ => offset += 1,
        }
    }
    bytes.len()
}

fn word_end(bytes: &[u8], mut offset: usize) -> usize {
    while bytes
        .get(offset)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || b".+-".contains(byte))
    {
        offset += 1;
    }
    offset
}

#[cfg(test)]
#[path = "../tests/json_tests.rs"]
mod tests;
