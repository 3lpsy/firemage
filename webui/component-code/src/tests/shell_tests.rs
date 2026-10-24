use crate::syntax::{Class, Syntax};

fn tokens(source: &str) -> Vec<(String, Class)> {
    let lines = Syntax::Shell.highlight(source);
    let rebuilt: Vec<String> = lines
        .iter()
        .map(|line| line.tokens().map(|(text, _)| text).collect())
        .collect();
    assert_eq!(rebuilt.join("\n"), source, "tokens lost bytes");
    lines
        .iter()
        .flat_map(|line| line.tokens().map(|(text, class)| (text.to_owned(), class)))
        .collect()
}
fn has(tokens: &[(String, Class)], text: &str, class: Class) -> bool {
    tokens
        .iter()
        .any(|token| token.0 == text && token.1 == class)
}

#[test]
fn highlighting_preserves_script_bytes_and_html_as_text() {
    let source = "#!/bin/sh\n# <script>alert('x')</script>\nexport LABEL=\"résumé 🐈 & <img>\"\nprintf '%s\\n' \"$LABEL\" ${HOME}\n";
    let tokens = tokens(source);
    assert!(has(&tokens, "#!/bin/sh", Class::Comment));
    assert!(has(&tokens, "export", Class::Keyword));
    assert!(has(&tokens, "${HOME}", Class::Variable));
    assert!(has(
        &tokens,
        "# <script>alert('x')</script>",
        Class::Comment
    ));
}

#[test]
fn multiline_and_unfinished_quotes_stay_strings_across_lines() {
    for source in [
        "'first\nsecond'",
        "\"first\\\"\nsecond\"",
        "'unfinished 🐈\n# still quoted",
        "\"unfinished\\",
    ] {
        let tokens = tokens(source);
        assert!(
            tokens.iter().all(|token| token.1 == Class::String),
            "{source:?}: {tokens:?}"
        );
    }
    assert!(has(&tokens("'a\n' fi"), "fi", Class::Keyword));
}

#[test]
fn heredocs_keep_body_comments_and_quotes_literal_until_delimiter() {
    let source =
        "cat <<'EOF'\n# literal \"unfinished\n<file>$VALUE</file>\nEOF\nif true; then exit; fi\n";
    let tokens = tokens(source);
    for body in ["# literal \"unfinished", "<file>$VALUE</file>", "EOF"] {
        assert!(has(&tokens, body, Class::String), "{body}");
    }
    assert!(has(&tokens, "if", Class::Keyword));
}

#[test]
fn queued_and_tab_indented_heredocs_stop_at_matching_delimiters() {
    let tokens = tokens("cat <<A <<-\"B\"\nfirst\nA\n\tsecond\n\tB\nexit\n");
    for body in ["first", "A", "\tsecond", "\tB"] {
        assert!(has(&tokens, body, Class::String), "{body}");
    }
    assert!(has(&tokens, "exit", Class::Keyword));
}

#[test]
fn quoted_delimiters_match_and_arithmetic_shifts_start_no_heredoc() {
    let quoted = tokens("cat <<\\EOF\n$HOME\nEOF\ncat <<E\"O\"F\nbody\nEOF\nexit\n");
    for body in ["$HOME", "body", "EOF"] {
        assert!(has(&quoted, body, Class::String), "{body}");
    }
    assert!(has(&quoted, "exit", Class::Keyword));
    let shifts = tokens("size=$((1 << 20))\n((size <<= 2))\nexit\n");
    assert!(shifts.iter().all(|token| token.1 != Class::String));
    assert!(has(&shifts, "exit", Class::Keyword));
}

#[test]
fn escaped_operators_and_here_strings_do_not_start_heredocs() {
    let tokens = tokens("echo \\#literal \\🐈\ncat <<<word\nexit\n");
    assert!(
        tokens
            .iter()
            .all(|token| token.1 != Class::Comment && token.1 != Class::String)
    );
    assert!(has(&tokens, "exit", Class::Keyword));
}
