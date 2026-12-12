use crate::{AssetSourceAuth, AssetSshAuth, normalize_git_url, validate_git_url};

#[test]
fn scp_git_paths_preserve_literal_url_delimiters() {
    let auth = AssetSourceAuth {
        ssh: Some(AssetSshAuth {
            username: "git".into(),
            private_key_secret: "key".into(),
            passphrase_secret: None,
            host_key: Default::default(),
        }),
        ..Default::default()
    };
    for (path, expected) in [
        ("team/repo.git", "/~/team/repo.git"),
        ("/srv/repo.git", "/srv/repo.git"),
        ("team/repo%20name.git", "/~/team/repo%2520name.git"),
        ("team/repo#tag.git", "/~/team/repo%23tag.git"),
        ("team/repo?tag.git", "/~/team/repo%3Ftag.git"),
        ("/srv/repo%23?x#y.git", "/srv/repo%2523%3Fx%23y.git"),
    ] {
        let source = format!("git@example.test:{path}");
        let normalized = normalize_git_url(&source).unwrap();
        assert_eq!(normalized, format!("ssh://git@example.test{expected}"));
        validate_git_url(&source, &auth).unwrap();
        validate_git_url(&normalized, &auth).unwrap();
        assert_eq!(normalize_git_url(&normalized).unwrap(), normalized);
    }
    let url = "ssh://git@example.test/~/team/repo%20name.git";
    assert_eq!(normalize_git_url(url).unwrap(), url);
}

#[test]
fn scp_git_ipv6_addresses_preserve_the_host_and_repository_path() {
    let auth = AssetSourceAuth {
        ssh: Some(AssetSshAuth {
            username: "git".into(),
            private_key_secret: "key".into(),
            passphrase_secret: None,
            host_key: Default::default(),
        }),
        ..Default::default()
    };
    for (path, expected) in [
        ("team/repo.git", "/~/team/repo.git"),
        ("/srv/repo.git", "/srv/repo.git"),
        (
            "team/repo%20?tag#name.git",
            "/~/team/repo%2520%3Ftag%23name.git",
        ),
    ] {
        let source = format!("git@[2001:db8::1]:{path}");
        let normalized = normalize_git_url(&source).unwrap();
        assert_eq!(normalized, format!("ssh://git@[2001:db8::1]{expected}"));
        validate_git_url(&source, &auth).unwrap();
        validate_git_url(&normalized, &auth).unwrap();
        assert_eq!(normalize_git_url(&normalized).unwrap(), normalized);
    }
    for source in [
        "git@[2001:db8::1]:",
        "git@[2001:db8::1:repo.git",
        "git@[example.test]:repo.git",
        "git@[2001:db8::1]:-repo.git",
        "other@[2001:db8::1]:repo.git",
    ] {
        assert!(validate_git_url(source, &auth).is_err(), "{source}");
    }
}
