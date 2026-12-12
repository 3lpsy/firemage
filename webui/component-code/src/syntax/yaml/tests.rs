use crate::syntax::{Class, Syntax};

fn tokens(source: &str) -> Vec<(String, Class)> {
    let lines = Syntax::Yaml.highlight(source);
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
// Adjacent plain spans merge, so plain text is found inside a larger plain token.
fn is_plain(tokens: &[(String, Class)], text: &str) -> bool {
    tokens
        .iter()
        .any(|token| token.1 == Class::Plain && token.0.contains(text))
}

#[test]
fn keys_values_lists_and_comments_are_classified() {
    let tokens = tokens(
        "%YAML 1.2\n---\n# agents <b>\nname: \"agent-dx\" # quoted\nreplicas: 3\nratio: -1.5e3\nenabled: true\nempty: ~\nurl: http://a.example:80/x\nbase: &base {cpu: 2, tags: [a, b]}\nworker: *base\nlist:\n  - name: 'it''s'\n  - !!str 012\n...\n",
    );
    for (text, class) in [
        ("%YAML 1.2", Class::Keyword),
        ("---", Class::Section),
        ("...", Class::Section),
        ("# agents <b>", Class::Comment),
        ("# quoted", Class::Comment),
        ("name", Class::Key),
        ("\"agent-dx\"", Class::String),
        ("3", Class::Number),
        ("-1.5e3", Class::Number),
        ("true", Class::Keyword),
        ("~", Class::Keyword),
        ("&base", Class::Variable),
        ("cpu", Class::Key),
        ("2", Class::Number),
        ("*base", Class::Variable),
        ("-", Class::Operator),
        ("'it''s'", Class::String),
        ("!!str", Class::Keyword),
    ] {
        assert!(has(&tokens, text, class), "{text} as {class:?}: {tokens:?}");
    }
    assert!(is_plain(&tokens, "http://a.example:80/x"));
    assert!(
        !has(&tokens, "a", Class::Key),
        "flow sequence items are values"
    );
}

#[test]
fn block_scalars_stay_strings_until_the_indent_returns() {
    let tokens = tokens(
        "script: |-\n  #!/bin/sh\n  key: \"not a key\"\n\n  echo done\nnext: 1\nitems:\n  - >\n    folded # text\n  - plain\n",
    );
    for body in [
        "  #!/bin/sh",
        "  key: \"not a key\"",
        "  echo done",
        "    folded # text",
    ] {
        assert!(has(&tokens, body, Class::String), "{body}: {tokens:?}");
    }
    assert!(has(&tokens, "|-", Class::Operator));
    assert!(has(&tokens, "next", Class::Key));
    assert!(is_plain(&tokens, "plain"));
}
