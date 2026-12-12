#![cfg(test)]

mod credentials_worker {
    pub mod certificates;
    pub mod fixture;
    pub mod machine;
    pub mod origin;
    pub mod tests;
    pub mod vm;
}

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--internal-identity-import-worker") => {
            return firemage_identity_import::run_inherited();
        }
        Some("--internal-identity-tls-worker") => return firemage_identity_tls::run_inherited(),
        Some("--fixture-vm") => return credentials_worker::vm::serve(),
        _ => {}
    }
    let args = firemage_identity_test_support::Arguments::from_args();
    firemage_identity_test_support::run(
        &args,
        vec![
            firemage_identity_test_support::trial(
                "certificate_only_api_renewal",
                credentials_worker::tests::certificates,
            ),
            firemage_identity_test_support::trial(
                "owner_disable_drains_live_tls",
                credentials_worker::tests::disable,
            ),
        ],
    )
    .exit();
}
