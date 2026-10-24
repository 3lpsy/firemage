use clap::Parser;

use super::command::strip_trailing_newline;

#[test]
fn strips_exactly_one_trailing_line_ending() {
    for (input, expected) in [
        ("token\n", "token"),
        ("token\r\n", "token"),
        ("token\n\n", "token\n"),
        ("token", "token"),
        ("\n", ""),
    ] {
        assert_eq!(strip_trailing_newline(input.to_owned()), expected);
    }
}

#[test]
fn no_newline_trim_requires_stdin() {
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "secret", "set", "api", "--no-newline-trim"])
            .is_err()
    );
    assert!(
        crate::args::Cli::try_parse_from([
            "firemage",
            "secret",
            "set",
            "api",
            "--stdin",
            "--no-newline-trim"
        ])
        .is_ok()
    );
}

#[test]
fn stdin_and_env_conflict() {
    assert!(
        crate::args::Cli::try_parse_from([
            "firemage", "secret", "set", "api", "--stdin", "--env", "TOKEN"
        ])
        .is_err()
    );
}
