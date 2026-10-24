use super::token::{Class, Spans};
use std::collections::VecDeque;

/// What a line inherits: an unfinished quote, or heredoc bodies queued by earlier lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    quote: Option<u8>,
    heredocs: VecDeque<(String, bool)>,
}

const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "function", "export", "return", "exit",
];

// Conservative shell tokens: unfinished quotes and heredoc bodies stay literal strings.
pub(crate) fn line(text: &str, state: &mut State, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let mut offset = 0;
    let mut arithmetic = 0;
    if let Some(quote) = state.quote {
        let (end, closed) = quoted_close(bytes, 0, quote);
        spans.push(end, Class::String);
        if !closed {
            return;
        }
        state.quote = None;
        offset = end;
    } else if let Some((delimiter, strip_tabs)) = state.heredocs.front() {
        let candidate = if *strip_tabs {
            text.trim_start_matches('\t')
        } else {
            text
        };
        if candidate == delimiter {
            state.heredocs.pop_front();
        }
        spans.push(text.len(), Class::String);
        return;
    }
    while offset < bytes.len() {
        let start = offset;
        let byte = bytes[offset];
        let class = match byte {
            b' ' | b'\t' | b'\r' => {
                offset += 1;
                while bytes
                    .get(offset)
                    .is_some_and(|next| matches!(next, b' ' | b'\t' | b'\r'))
                {
                    offset += 1;
                }
                Class::Plain
            }
            b'#' if start == 0
                || bytes[start - 1].is_ascii_whitespace()
                || b";|&()".contains(&bytes[start - 1]) =>
            {
                offset = bytes.len();
                Class::Comment
            }
            b'\'' | b'"' => {
                let (end, closed) = quoted_close(bytes, offset + 1, byte);
                if !closed {
                    state.quote = Some(byte);
                }
                offset = end;
                Class::String
            }
            b'$' => {
                offset = variable_end(text, offset + 1);
                Class::Variable
            }
            b'\\' => {
                offset += 1;
                if let Some(next) = text[offset..].chars().next() {
                    offset += next.len_utf8();
                }
                Class::Plain
            }
            b';' | b'|' | b'&' | b'<' | b'>' | b'(' | b')' => {
                offset = operator_end(text, offset, state, &mut arithmetic);
                Class::Operator
            }
            _ => {
                offset = word_end(text, offset);
                if KEYWORDS.contains(&&text[start..offset]) {
                    Class::Keyword
                } else {
                    Class::Plain
                }
            }
        };
        spans.push(offset, class);
    }
}

// End of a quoted string scanned from inside it at `offset`, or the line end when unfinished.
fn quoted_close(bytes: &[u8], mut offset: usize, quote: u8) -> (usize, bool) {
    while offset < bytes.len() {
        if bytes[offset] == quote {
            return (offset + 1, true);
        }
        if quote == b'"' && bytes[offset] == b'\\' {
            offset += 1;
        }
        offset += 1;
    }
    (bytes.len(), false)
}

fn variable_end(text: &str, offset: usize) -> usize {
    let bytes = text.as_bytes();
    match bytes.get(offset) {
        Some(b'{') => text[offset..]
            .find('}')
            .map_or(bytes.len(), |index| offset + index + 1),
        Some(next) if b"@*#?$!-0123456789".contains(next) => offset + 1,
        _ => {
            let mut end = offset;
            while bytes
                .get(end)
                .is_some_and(|next| next.is_ascii_alphanumeric() || *next == b'_')
            {
                end += 1;
            }
            end
        }
    }
}

// `<<` shifts inside `((`..`))` on this line; elsewhere `<<<` is a here-string and `<<` or
// `<<-` queues a heredoc whose body starts on the next line.
fn operator_end(text: &str, offset: usize, state: &mut State, arithmetic: &mut usize) -> usize {
    let bytes = text.as_bytes();
    let doubled = bytes.get(offset + 1) == Some(&bytes[offset]);
    match bytes[offset] {
        b'(' if doubled => *arithmetic += 1,
        b')' if doubled && *arithmetic > 0 => *arithmetic -= 1,
        b'<' if doubled && *arithmetic > 0 => {}
        b'<' if doubled => {
            if bytes.get(offset + 2) == Some(&b'<') {
                return offset + 3;
            }
            if let Some(delimiter) = heredoc_delimiter(&text[offset + 2..]) {
                state.heredocs.push_back(delimiter);
            }
        }
        _ => return offset + 1,
    }
    offset + 2
}

fn word_end(text: &str, offset: usize) -> usize {
    let bytes = text.as_bytes();
    let mut end = offset + text[offset..].chars().next().map_or(1, char::len_utf8);
    while end < bytes.len()
        && !bytes[end].is_ascii_whitespace()
        && !b"'\"$\\;|&<>()".contains(&bytes[end])
    {
        end += text[end..].chars().next().map_or(1, char::len_utf8);
    }
    end
}

// The delimiter word with quotes and backslashes removed, as the shell matches it.
fn heredoc_delimiter(tail: &str) -> Option<(String, bool)> {
    let strip_tabs = tail.starts_with('-');
    let tail = if strip_tabs { &tail[1..] } else { tail };
    let mut chars = tail.trim_start_matches([' ', '\t']).chars();
    let (mut delimiter, mut quote) = (String::new(), None);
    while let Some(ch) = chars.next() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => delimiter.push(ch),
            None if matches!(ch, '\'' | '"') => quote = Some(ch),
            None if ch == '\\' => delimiter.extend(chars.next()),
            None if ch.is_whitespace() || ";|&<>()".contains(ch) => break,
            None => delimiter.push(ch),
        }
    }
    (quote.is_none() && !delimiter.is_empty()).then_some((delimiter, strip_tabs))
}

#[cfg(test)]
#[path = "../tests/shell_tests.rs"]
mod tests;
