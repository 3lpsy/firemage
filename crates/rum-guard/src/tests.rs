//! Each rule refuses what it guards and passes neutral text, so a broken pattern cannot pass the
//! tree silently.
use crate::pins::SdkPin;
use crate::rules::{self, Scope, insensitive, lines};
use crate::toml_scan::offending_tables;

type Outcome = Result<(), String>;

fn expect(pattern: &str, refused: &str, passing: &str) -> Outcome {
    let pattern = insensitive(pattern).map_err(|e| e.to_string())?;
    assert!(pattern.is_match(refused), "pattern misses: {refused}");
    assert!(!pattern.is_match(passing), "pattern overreaches: {passing}");
    Ok(())
}

#[test]
fn compile_time_and_build_script_reads_are_refused() -> Outcome {
    expect(
        rules::COMPILED_IN,
        r#"const T: &str = env!("FIREMAGE_RUM_CLIENT_TOKEN");"#,
        r#"env!("CARGO_PKG_VERSION"); // FIREMAGE_INSTRUMENT"#,
    )?;
    expect(
        rules::WORD,
        r#"println!("cargo:rerun-if-env-changed=FIREMAGE_RUM_SITE");"#,
        r#"println!("cargo:rerun-if-changed=instrument");"#,
    )?;
    // Case-insensitive letters stay letters: INSTRUMENT holds no RUM word.
    expect(rules::WORD, "RUM_SITE", "INSTRUMENT")
}

#[test]
fn build_flags_and_features_are_refused() -> Outcome {
    expect(
        rules::DOCKER_ARG,
        "ARG FIREMAGE_RUM_ENABLED=true",
        "ENV FIREMAGE_LISTEN=0.0.0.0:8080",
    )?;
    expect(rules::DOCKER_ARG, "ENV RUM_SITE=rum.example", "ARG DRUMS=1")?;
    expect(
        rules::CFG_FLAG,
        r#"RUSTFLAGS="--cfg rum_enabled""#,
        r#"RUSTFLAGS="--cfg tokio_unstable""#,
    )?;
    expect(
        rules::CFG_FLAG,
        r#"rustflags = ["--cfg", "rum"]"#,
        r#"rustflags = ["--cfg", "tokio_unstable"]"#,
    )?;
    expect(rules::FEATURE, "rum = []", "instrument = []")
}

#[test]
fn shipped_settings_are_refused() -> Outcome {
    expect(
        rules::ENV_ON,
        "FIREMAGE_RUM='enabled = true'",
        "FIREMAGE_RUM='enabled = false'",
    )?;
    expect(
        rules::ENV_VALUE,
        r#"--rum 'site = "rum.example"'"#,
        r#"--rum 'site = ""'"#,
    )?;
    expect(
        rules::ENV_SET,
        "  FIREMAGE_RUM: |",
        "  # FIREMAGE_RUM is set by the deployment",
    )
}

#[test]
fn dockerfile_continuations_join_before_matching() -> Outcome {
    let joined = lines(
        Scope::Dockerfiles,
        "ENV A=1 \\\n    FIREMAGE_RUM_SITE=rum.example\nRUN true\n",
    );
    let pattern = insensitive(rules::DOCKER_ARG).map_err(|e| e.to_string())?;
    assert_eq!(joined.len(), 2, "{joined:?}");
    assert!(
        pattern.is_match(&joined[0]),
        "the Dockerfile check misses a continued ENV"
    );
    assert!(!pattern.is_match(&joined[1]));
    Ok(())
}

#[test]
fn scopes_follow_the_pathspecs() {
    assert!(Scope::Shipped.is_covering(".env.example"));
    assert!(Scope::Shipped.is_covering("ci/docker/testing/compose/compose.yml"));
    assert!(!Scope::Shipped.is_covering("crates/server/src/serve.rs"));
    assert!(Scope::BuildScripts.is_covering("crates/server/build.rs"));
    assert!(Scope::CfgCarriers.is_covering(".forgejo/workflows/ci.yml"));
    assert!(!Scope::CfgCarriers.is_covering("Cargo.toml"));
    assert!(Scope::BuildFiles.is_covering("ci/docker/build/Dockerfile"));
    assert!(!Scope::BuildFiles.is_covering(".env.example"));
}

#[test]
fn the_toml_check_refuses_every_on_spelling() {
    for on in [
        "[server.rum]\nenabled = true\n",
        "[ server . rum ]\norganization = 'example-org'\n",
        "[server]\nrum = { \"enabled\" = true }\n",
        "server.rum.site = \"rum.example\"\n",
        "server = { rum = { client_token = \"t\" } }\n",
    ] {
        assert_ne!(
            offending_tables(on),
            Ok(vec![]),
            "the TOML check misses: {on}"
        );
    }
    assert!(offending_tables("[server.rum]\nenabled = tru\n").is_err());
    let neutral = "[server.rum]\n# enabled = true\nenabled = false\nsite = \"\"\n[server]\nsite = \"x\"\n\
                   [drum]\nenabled = true\n";
    assert_eq!(offending_tables(neutral), Ok(vec![]));
}

#[test]
fn bundle_pins_name_the_same_bytes_at_the_served_paths() -> Outcome {
    let local = SdkPin::local(
        "package = \"@o/rum\"\nversion = \"1.2.3\"\ntarball_sha256 = \"aa\"\nbundle_sha256 = \"bb\"\nlicense_sha256 = \"cc\"\n",
    )?;
    let spec = |bundle: &str| {
        format!(
            "[[packages]]\npackage = \"@o/rum\"\nversion = \"1.2.3\"\ntarball_sha256 = \"sha256:aa\"\n\
             files = {{ \"bundle/openobserve-rum.js\" = {{ destination = \"{bundle}\", sha256 = \"sha256:bb\" }}, \
             \"LICENSE\" = {{ destination = \"assets/vendor/openobserve-rum-LICENSE\", sha256 = \"sha256:cc\" }} }}\n"
        )
    };
    assert_eq!(
        SdkPin::bundled(&spec("assets/vendor/openobserve-rum.js"), "@o/rum"),
        Ok(local)
    );
    assert!(SdkPin::bundled(&spec("vendor/openobserve-rum.js"), "@o/rum").is_err());
    assert!(SdkPin::bundled(&spec("assets/vendor/openobserve-rum.js"), "@o/other").is_err());
    Ok(())
}
