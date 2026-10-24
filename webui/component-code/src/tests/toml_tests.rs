use crate::syntax::{Class, Syntax};

fn tokens(source: &str) -> Vec<(String, Class)> {
    let lines = Syntax::Toml.highlight(source);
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
fn sections_keys_values_and_comments_are_classified() {
    let tokens = tokens(
        "# server <b>\n[server]\nlisten = \"127.0.0.1:9876\" # local\nsession_ttl = 28_800\n\n[[vms]]\nsite.\"name\" = 'a'\nenabled = true\nwhen = 1979-05-27T07:32:00Z\n",
    );
    assert!(has(&tokens, "# server <b>", Class::Comment));
    assert!(has(&tokens, "[server]", Class::Section));
    assert!(has(&tokens, "[[vms]]", Class::Section));
    assert!(has(&tokens, "listen", Class::Key));
    assert!(has(&tokens, "\"127.0.0.1:9876\"", Class::String));
    assert!(has(&tokens, "# local", Class::Comment));
    assert!(has(&tokens, "28_800", Class::Number));
    assert!(has(&tokens, "site.\"name\"", Class::Key));
    assert!(has(&tokens, "true", Class::Keyword));
    assert!(has(&tokens, "1979-05-27T07:32:00Z", Class::Number));
}

#[test]
fn inline_tables_mark_keys_but_array_strings_stay_values() {
    let tokens = tokens("rules = [\n  \"a.example\",\n  { host = \"x\", port = 443 },\n]\n");
    assert!(has(&tokens, "\"a.example\"", Class::String));
    assert!(has(&tokens, "host", Class::Key));
    assert!(has(&tokens, "port", Class::Key));
    assert!(has(&tokens, "443", Class::Number));
}

#[test]
fn multiline_strings_continue_until_their_closing_quotes() {
    let tokens = tokens(
        "userdata = \"\"\"#!/bin/sh\n# not a comment\nkey = \"x\"\n\"\"\"\nafter = 1\nraw = '''\n[not.section]\n'''\n",
    );
    for body in [
        "# not a comment",
        "key = \"x\"",
        "\"\"\"",
        "[not.section]",
        "'''",
    ] {
        assert!(has(&tokens, body, Class::String), "{body}");
    }
    assert!(has(&tokens, "after", Class::Key));
    assert!(has(&tokens, "raw", Class::Key));
}
