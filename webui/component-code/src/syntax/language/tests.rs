use super::*;

#[test]
fn detection_uses_extension_then_shebang_then_plain() {
    for (filename, content, syntax) in [
        ("agent-init.SH", "", Syntax::Shell),
        ("config.toml", "#!/bin/sh", Syntax::Toml),
        ("settings.json", "", Syntax::Json),
        ("compose.YML", "", Syntax::Yaml),
        ("agents.yaml", "", Syntax::Yaml),
        ("init", "#!/usr/bin/env bash\necho", Syntax::Shell),
        ("user-data", "#!/bin/sh -eu\n", Syntax::Shell),
        ("run.py", "#!/usr/bin/python3\n", Syntax::Plain),
        ("known_hosts", "host ssh-ed25519 AAAA", Syntax::Plain),
        ("archive", "", Syntax::Plain),
    ] {
        assert_eq!(Syntax::detect(filename, content), syntax, "{filename}");
    }
}

#[test]
fn every_syntax_keeps_lines_and_bytes() {
    let source = "a = \"<b>\" 🐈\r\n\n# last";
    for syntax in Syntax::ALL {
        let lines = syntax.highlight(source);
        assert_eq!(lines.len(), 3);
        let rebuilt: Vec<String> = lines
            .iter()
            .map(|line| line.tokens().map(|(text, _)| text).collect())
            .collect();
        assert_eq!(rebuilt.join("\n"), source, "{syntax:?}");
    }
    assert!(
        Syntax::Plain
            .highlight(source)
            .iter()
            .all(|line| line.tokens().all(|(_, class)| class == Class::Plain))
    );
}

#[test]
fn select_slugs_round_trip() {
    for syntax in Syntax::ALL {
        assert_eq!(Syntax::from_slug(syntax.slug()), syntax);
    }
    assert_eq!(Syntax::from_slug("ini"), Syntax::Plain);
}

#[test]
fn binary_extensions_are_not_text_candidates() {
    for name in [
        "agent-init.sh",
        "known_hosts",
        "config.TOML",
        "Dockerfile",
        "ca.pem",
    ] {
        assert!(is_likely_text(name), "{name}");
    }
    for name in ["rootfs.ext4", "overlay.tar.GZ", "logo.png", "cert.der"] {
        assert!(!is_likely_text(name), "{name}");
    }
}
