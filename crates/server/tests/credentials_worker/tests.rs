use super::{
    certificates::{Authority, key},
    fixture::Fixture,
    origin::Origin,
};
use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::ManagedIdentity;
use openssl::{pkcs12::Pkcs12, x509::X509Req};
use serde_json::{Value, json};
use std::time::Duration;

fn run(future: impl std::future::Future<Output = anyhow::Result<()>>) -> anyhow::Result<()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _serial = SERIAL.lock().unwrap();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async { tokio::time::timeout(Duration::from_secs(70), future).await? })
}
pub fn certificates() -> anyhow::Result<()> {
    run(certificate_contracts())
}
pub fn disable() -> anyhow::Result<()> {
    run(disable_contract())
}

async fn certificate_contracts() -> anyhow::Result<()> {
    let mut fixture = Fixture::new().await?;
    let ca = Authority::new()?;
    let generated: ManagedIdentity = serde_json::from_value(
        fixture
            .api(
                0,
                "POST",
                "/v1/identities/import",
                json!({
                    "alias":"generated", "purpose":"https_client",
                    "source":{"kind":"generate","algorithm":"ecdsa_p256","csr_subject":"fixture"}
                }),
            )
            .await?,
    )?;
    anyhow::ensure!(
        generated.active.certificate.is_none(),
        "generated key already has an issued certificate"
    );
    let private = fixture.private(0, &generated).await?;
    let csr = X509Req::from_pem(&fixture.material(0, &generated, "csr").await?)?;
    let public = csr.public_key()?;
    anyhow::ensure!(csr.verify(&public)?, "generated CSR signature is invalid");
    let certificate = ca.issue(&public, 10, true)?;
    let path = format!("/v1/identities/{}/certificate", generated.id);
    let upload = json!({"generation":generated.generation,"certificate_base64":STANDARD.encode(ca.chain(&certificate)?)});
    let activated: ManagedIdentity =
        serde_json::from_value(fixture.api(0, "POST", &path, upload.clone()).await?)?;
    anyhow::ensure!(
        activated.active.fingerprint == generated.active.fingerprint,
        "certificate upload changed the key"
    );
    anyhow::ensure!(
        *fixture.private(0, &activated).await? == *private,
        "certificate upload changed protected private bytes"
    );
    anyhow::ensure!(
        activated.active.revision == 2 && activated.generation == generated.generation + 1,
        "certificate upload did not publish a new revision"
    );
    anyhow::ensure!(
        activated.status == firemage_wire::IdentityStatus::Ready,
        "issued certificate is not ready"
    );
    anyhow::ensure!(
        !fixture.raw(0, "POST", &path, upload).await?.0.is_success(),
        "stale certificate publication succeeded"
    );

    let manual_key = key()?;
    let old = ca.issue(&manual_key, 20, true)?;
    let mut chain = openssl::stack::Stack::new()?;
    chain.push(ca.certificate.clone())?;
    let mut container = Pkcs12::builder();
    container
        .name("manual")
        .pkey(&manual_key)
        .cert(&old)
        .ca(chain);
    let encrypted = container.build2("fixture-passphrase")?.to_der()?;
    let manual: ManagedIdentity = serde_json::from_value(fixture.api(0, "POST", "/v1/identities/import", json!({
        "alias":"manual", "purpose":"https_client", "unlock_mode":"manual",
        "source":{"kind":"upload","private_key_base64":STANDARD.encode(&encrypted)},"passphrase":"fixture-passphrase"
    })).await?)?;
    anyhow::ensure!(
        *fixture.private(0, &manual).await? == encrypted,
        "manual import persisted decrypted private material"
    );
    let mut origin = Origin::new(&ca).await?;
    let machine = fixture.machine(0, &manual, &ca, origin.port).await?;
    let unlock = format!("/v1/identities/{}/unlock", manual.id);
    let lock = format!("/v1/identities/{}/lock", manual.id);
    let unlock_input = json!({"vm_ids":[machine.id],"passphrase":"fixture-passphrase"});
    fixture
        .api(0, "POST", &unlock, unlock_input.clone())
        .await?;
    fixture.ready(0, &machine).await?;
    let mut before = machine.get().await?;
    anyhow::ensure!(before.status().is_success(), "initial PFX request failed");
    let old_session = origin.session().await?;
    anyhow::ensure!(
        old_session.certificate == old.to_der()?,
        "initial worker presented the wrong certificate"
    );
    anyhow::ensure!(
        before.chunk().await?.is_some(),
        "initial TLS session did not carry HTTP"
    );

    let replacement = ca.issue(&manual_key, 21, true)?;
    let path = format!("/v1/identities/{}/certificate", manual.id);
    let update = json!({"generation":manual.generation,"certificate_base64":STANDARD.encode(ca.chain(&replacement)?),"passphrase":"fixture-passphrase"});
    let other_key = key()?;
    let wrong_key = ca.issue(&other_key, 22, true)?;
    for body in [
        json!({"generation":manual.generation,"certificate_base64":STANDARD.encode(ca.chain(&replacement)?),"passphrase":"wrong"}),
        json!({"generation":manual.generation,"certificate_base64":STANDARD.encode(ca.chain(&wrong_key)?),"passphrase":"fixture-passphrase"}),
    ] {
        anyhow::ensure!(
            !fixture.raw(0, "POST", &path, body).await?.0.is_success(),
            "invalid certificate update succeeded"
        );
        let current = fixture
            .runtime
            .managed_identity(&fixture.users[0].id, &manual.id)
            .await?;
        anyhow::ensure!(
            current.active.revision == manual.active.revision
                && current.generation == manual.generation,
            "failed renewal changed authority"
        );
    }
    let renewed: ManagedIdentity =
        serde_json::from_value(fixture.api(0, "POST", &path, update).await?)?;
    tokio::time::timeout(Duration::from_secs(2), old_session.closed).await??;
    anyhow::ensure!(
        renewed.active.fingerprint == manual.active.fingerprint,
        "renewal replaced the key"
    );
    anyhow::ensure!(
        *fixture.private(0, &renewed).await? == encrypted,
        "renewal retained plaintext or replaced the encrypted original"
    );
    anyhow::ensure!(
        renewed.active.revision == 2 && renewed.generation == manual.generation + 1,
        "renewal did not publish new authority"
    );
    fixture
        .api(0, "POST", &lock, json!({"vm_ids":[machine.id]}))
        .await?;
    anyhow::ensure!(
        !fixture
            .raw(
                0,
                "POST",
                &unlock,
                json!({"vm_ids":[machine.id],"passphrase":"wrong"})
            )
            .await?
            .0
            .is_success(),
        "wrong unlock passphrase succeeded"
    );
    fixture.api(0, "POST", &unlock, unlock_input).await?;
    fixture.ready(0, &machine).await?;
    let after = machine.get().await?;
    anyhow::ensure!(
        after.status().is_success(),
        "renewed credential request failed"
    );
    let new_session = origin.session().await?;
    anyhow::ensure!(
        new_session.certificate == replacement.to_der()?,
        "unlock used the stale certificate embedded in the PFX"
    );
    fixture.shutdown().await;
    println!(
        "generated CSR activation and manual PFX renewal/unlock presented the new certificate"
    );
    Ok(())
}

async fn disable_contract() -> anyhow::Result<()> {
    let mut fixture = Fixture::new().await?;
    let ca = Authority::new()?;
    let key = key()?;
    let certificate = ca.issue(&key, 30, true)?;
    let mut origin = Origin::new(&ca).await?;
    let mut machines = Vec::new();
    let mut workers = Vec::new();
    let mut previous = super::vm::tls_workers()?;
    for user in 0..2 {
        let identity: ManagedIdentity = serde_json::from_value(fixture.api(user, "POST", "/v1/identities/import", json!({
            "alias":"client","purpose":"https_client","source":{"kind":"upload","private_key_base64":STANDARD.encode(key.private_key_to_pem_pkcs8()?)},
            "certificate_base64":STANDARD.encode(ca.chain(&certificate)?)
        })).await?)?;
        let machine = fixture.machine(user, &identity, &ca, origin.port).await?;
        fixture.ready(user, &machine).await?;
        let current = super::vm::tls_workers()?;
        let added = current.difference(&previous).copied().collect::<Vec<_>>();
        anyhow::ensure!(
            added.len() == 1,
            "expected one confined TLS worker for the new owner, got {added:?}"
        );
        workers.push(super::vm::Lifetime::capture(added[0])?);
        previous = current;
        machines.push(machine);
    }
    let mut first = machines[0]
        .get()
        .await
        .context("first owner initial TLS connection")?;
    anyhow::ensure!(
        first.status().is_success() && first.chunk().await?.is_some(),
        "first owner's session was not established"
    );
    let first_session = origin.session().await?;
    let mut second = machines[1]
        .get()
        .await
        .context("second owner initial TLS connection")?;
    anyhow::ensure!(
        second.status().is_success() && second.chunk().await?.is_some(),
        "second owner's session was not established"
    );
    let mut second_session = origin.session().await?;
    fixture
        .api(
            1,
            "PUT",
            &format!("/v1/users/{}", fixture.users[0].id),
            json!({"username":"first","admin":true,"disabled":true}),
        )
        .await?;
    anyhow::ensure!(
        workers[0].is_exited()?,
        "disable acknowledged before the affected worker exited"
    );
    anyhow::ensure!(
        !workers[1].is_exited()?,
        "disable stopped another owner's worker"
    );
    tokio::time::timeout(Duration::from_secs(2), first_session.closed).await??;
    let ended = tokio::time::timeout(Duration::from_secs(2), first.chunk()).await?;
    anyhow::ensure!(
        ended.is_err() || ended?.is_none(),
        "disabled owner's TLS stream remained usable"
    );
    // Revocation may close the CONNECT tunnel before an HTTP response can be returned.
    if let Ok(response) = machines[0].get().await {
        anyhow::ensure!(
            !response.status().is_success(),
            "disabled owner reconnected with its private credential"
        );
    }
    anyhow::ensure!(
        matches!(
            origin.sessions.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "disabled owner authenticated a new TLS session"
    );
    anyhow::ensure!(
        matches!(
            second_session.closed.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "another owner's established session was stopped"
    );
    anyhow::ensure!(
        machines[1]
            .get()
            .await
            .context("unaffected owner TLS reconnect")?
            .status()
            .is_success(),
        "another owner could not reconnect"
    );
    let (denied, _) = fixture.raw(0, "GET", "/v1/identities", Value::Null).await?;
    anyhow::ensure!(
        matches!(
            denied,
            axum::http::StatusCode::UNAUTHORIZED | axum::http::StatusCode::FORBIDDEN
        ),
        "disabled owner's API authentication remained valid"
    );
    fixture.shutdown().await;
    println!(
        "owner-disable API drained established TLS and denied reconnect while another owner remained live"
    );
    Ok(())
}
