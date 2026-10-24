use crate::syntax::{Class, Syntax};

#[test]
fn keys_strings_numbers_and_literals_are_classified() {
    let source = "{\n  \"listen\": \"127.0.0.1:9876\",\n  \"ttl\" : -1.5e3,\n  \"html\": \"<img src=x>\\\"\",\n  \"on\": [true, null]\n}";
    let lines = Syntax::Json.highlight(source);
    let rebuilt: Vec<String> = lines
        .iter()
        .map(|line| line.tokens().map(|(text, _)| text).collect())
        .collect();
    assert_eq!(rebuilt.join("\n"), source);
    let tokens: Vec<_> = lines.iter().flat_map(|line| line.tokens()).collect();
    for (text, class) in [
        ("\"listen\"", Class::Key),
        ("\"ttl\"", Class::Key),
        ("\"127.0.0.1:9876\"", Class::String),
        ("\"<img src=x>\\\"\"", Class::String),
        ("-1.5e3", Class::Number),
        ("true", Class::Keyword),
        ("null", Class::Keyword),
    ] {
        assert!(tokens.contains(&(text, class)), "{text}");
    }
}
