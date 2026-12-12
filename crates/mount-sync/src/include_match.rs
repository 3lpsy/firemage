#[derive(Clone, Copy)]
enum Token {
    Byte(u8),
    Any,
    Star,
    Directories,
}

/// Includes accept **/ as zero or more directories. Excludes retain their original syntax.
pub(crate) fn is_match(pattern: &[u8], value: &[u8]) -> bool {
    if !pattern.windows(3).any(|part| part == b"**/") {
        return crate::ignore::is_match(pattern, value);
    }
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < pattern.len() {
        if (at == 0 || pattern[at - 1] == b'/') && pattern[at..].starts_with(b"**/") {
            tokens.push(Token::Directories);
            at += 3;
        } else {
            tokens.push(match pattern[at] {
                b'*' => Token::Star,
                b'?' => Token::Any,
                byte => Token::Byte(byte),
            });
            at += 1;
        }
    }
    let mut active = vec![false; tokens.len() + 1];
    let mut directories = vec![false; tokens.len()];
    let mut next = active.clone();
    let mut next_directories = directories.clone();
    active[0] = true;
    advance(&tokens, &mut active);
    for byte in value {
        next.fill(false);
        next_directories.fill(false);
        for (at, token) in tokens.iter().enumerate() {
            if matches!(token, Token::Directories) && (active[at] || directories[at]) {
                next_directories[at] = true;
                if *byte == b'/' {
                    next[at + 1] = true;
                }
            } else if active[at] {
                match token {
                    Token::Star => next[at] = true,
                    Token::Any => next[at + 1] = true,
                    Token::Byte(expected) if expected == byte => next[at + 1] = true,
                    _ => {}
                }
            }
        }
        advance(&tokens, &mut next);
        std::mem::swap(&mut active, &mut next);
        std::mem::swap(&mut directories, &mut next_directories);
    }
    active[tokens.len()]
}

fn advance(tokens: &[Token], active: &mut [bool]) {
    for (at, token) in tokens.iter().enumerate() {
        if active[at] && matches!(token, Token::Star | Token::Directories) {
            active[at + 1] = true;
        }
    }
}
