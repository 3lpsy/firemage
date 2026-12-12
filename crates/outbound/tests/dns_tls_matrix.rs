#![cfg(test)]

mod matrix;

#[test]
fn explicit_host_trust_errors_are_terminal() {
    if std::env::var_os("FIREMAGE_INVALID_TRUST_CHILD").is_some() {
        let cert = rcgen::generate_simple_self_signed(vec!["origin.test".into()]).unwrap();
        let error = firemage_outbound::transport::validate_ca_pem(&cert.cert.pem()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("configured host TLS trust could not be loaded")
        );
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let malformed = directory.path().join("malformed.pem");
    std::fs::write(
        &malformed,
        "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    for (variable, path) in [
        ("SSL_CERT_FILE", directory.path().join("missing")),
        ("SSL_CERT_DIR", directory.path().join("missing")),
        ("SSL_CERT_FILE", malformed),
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "explicit_host_trust_errors_are_terminal"])
            .env_remove("SSL_CERT_FILE")
            .env_remove("SSL_CERT_DIR")
            .env(variable, path)
            .env("FIREMAGE_INVALID_TRUST_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }
}

#[test]
fn counted_dns_and_separate_tls_roots_across_transports() {
    if std::env::var_os("FIREMAGE_DNS_MATRIX_CHILD").is_some() {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(matrix::run());
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let resolver = directory.path().join("resolv.conf");
    std::fs::write(
        &resolver,
        "nameserver 127.0.0.1\noptions timeout:1 attempts:1\n",
    )
    .unwrap();
    let output = std::process::Command::new("bwrap")
        .env_remove("SSL_CERT_FILE")
        .env_remove("SSL_CERT_DIR")
        .args([
            "--unshare-user",
            "--unshare-net",
            "--uid",
            "0",
            "--gid",
            "0",
            "--cap-add",
            "CAP_NET_BIND_SERVICE",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/etc",
            "--ro-bind",
        ])
        .arg(resolver)
        .arg("/etc/resolv.conf")
        .args(["--setenv", "FIREMAGE_DNS_MATRIX_CHILD", "1", "--"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "counted_dns_and_separate_tls_roots_across_transports",
            "--nocapture",
        ])
        .output()
        .expect("bubblewrap is required for isolated DNS acceptance");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}
