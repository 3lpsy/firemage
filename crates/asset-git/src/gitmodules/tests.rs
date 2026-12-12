use super::validate;

#[test]
fn includes_are_rejected_before_config_parsing() {
    for content in [
        "[include]\npath = /host/sentinel\n",
        "\u{feff}\t[InClUdE]\r\n path = \"/host/\\\r\nsentinel\"\r\n",
        "[includeIf \"gitdir:**\"]\npath = /host/sentinel\n",
        " [INCLUDEIF.gitdir:**]\npath = /host/sentinel\n",
        "[submodule \"quoted \\\" ]\"][include]\npath = /host/sentinel\n",
        "[submodule \"safe\"] [includeIf \"onbranch:main\"] path = /host/sentinel\n",
    ] {
        assert_eq!(
            validate(content.as_bytes()).unwrap_err().to_string(),
            "Git .gitmodules includes are not allowed",
            "{content:?}"
        );
    }
}

#[test]
fn ordinary_submodule_values_and_comments_remain_valid() {
    for content in [
        "# [include] is only a comment\n[submodule \"child\"]\npath = vendor/child\nurl = ../child\n",
        "[submodule \"name [include] \\\" suffix\"]\npath = vendor/child\nurl = \"https://example.test/\\\nchild\"\n",
        "[submodule.child]\npath = vendor/child\nurl = ../child\n",
    ] {
        validate(content.as_bytes()).unwrap();
    }
}
