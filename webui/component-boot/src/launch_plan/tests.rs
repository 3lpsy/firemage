use super::command_text;
use serde_json::json;

#[test]
fn copied_launch_arguments_survive_shell_parsing() {
    let arguments = [
        "",
        "plain",
        "space here",
        "it's quoted",
        "$(printf altered)",
        "x; exit 99",
        "`printf changed`",
        "*.img",
        "line\nbreak",
        "résumé",
    ];
    let command = command_text(&json!(arguments));
    let result = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("set -- {command}; printf '%s\\0' \"$@\""))
        .output()
        .unwrap();
    assert!(result.status.success());
    let expected = arguments
        .iter()
        .flat_map(|argument| argument.bytes().chain([0]))
        .collect::<Vec<_>>();
    assert_eq!(result.stdout, expected);
}
