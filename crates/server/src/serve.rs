use crate::{App, router};
use std::sync::Arc;

/// `serve_managed` without a configuration file the admin API can edit.
pub async fn serve(config: firemage_config::Server) -> anyhow::Result<()> {
    serve_managed(config.clone(), None, config).await
}
/// Runs the API until a shutdown signal, then stops egress, services and mount workers.
pub async fn serve_managed(
    config: firemage_config::Server,
    path: Option<std::path::PathBuf>,
    overrides: firemage_config::Server,
) -> anyhow::Result<()> {
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        data_dir = %config.data_dir().display(),
        log_file = config.log_path.is_some(),
        "firemage starting"
    );
    let management = Arc::new(firemage_config::ManagedConfig::new(
        path,
        overrides,
        config.clone(),
    ));
    let engine = firemage_engine::Engine::open(config).await?;
    let started = std::time::Instant::now();
    engine.runtime.recover_live_updates().await?;
    engine.recover_egress().await?;
    engine.runtime.activate_services().await?;
    tracing::info!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        "recovery finished"
    );
    let mut state = App::new(engine.runtime.clone())?;
    state.management = management;
    let updates = crate::update_install::UpdateController::enabled();
    state.updates = updates.clone();
    let app = router(state);
    let refresh = engine.spawn_refresh_loop(std::time::Duration::from_secs(5));
    let config = engine.config().clone();
    let serving = async {
        match config.ensure_listener()? {
            firemage_config::Listener::Unix(path) => {
                let socket =
                    crate::socket::bind(&path, config.unix_socket_mode()?, config.unix_socket_gid)
                        .await?;
                let (listener, _socket_guard) = socket;
                tracing::info!(socket = %path.display(), "listening");
                firemage_engine::UpdateJournal::mark_ready(&engine.config().data_dir())?;
                crate::update_install::shutdown::drain(
                    &updates,
                    std::future::IntoFuture::into_future(
                        axum::serve(listener, app).with_graceful_shutdown(
                            crate::update_install::shutdown::signal(updates.clone()),
                        ),
                    ),
                )
                .await?;
            }
            // `ensure_listener` already refused public listeners without TLS.
            firemage_config::Listener::Tcp { address, .. } => {
                let listener = crate::tcp::bind(address)?;
                let tls = config.tls_cert.is_some() && config.tls_key.is_some();
                tracing::info!(%address, tls, "listening");
                if let (Some(cert), Some(key)) = (config.tls_cert, config.tls_key) {
                    let tls =
                        axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
                    let handle = axum_server::Handle::new();
                    let stop = handle.clone();
                    let shutdown_updates = updates.clone();
                    tokio::spawn(async move {
                        crate::update_install::shutdown::signal(shutdown_updates).await;
                        stop.graceful_shutdown(Some(std::time::Duration::from_secs(10)));
                    });
                    firemage_engine::UpdateJournal::mark_ready(&engine.config().data_dir())?;
                    axum_server::from_tcp_rustls(listener.into_std()?, tls)?
                        .handle(handle)
                        .serve(app.into_make_service())
                        .await?;
                } else {
                    firemage_engine::UpdateJournal::mark_ready(&engine.config().data_dir())?;
                    crate::update_install::shutdown::drain(
                        &updates,
                        std::future::IntoFuture::into_future(
                            axum::serve(listener, app).with_graceful_shutdown(
                                crate::update_install::shutdown::signal(updates.clone()),
                            ),
                        ),
                    )
                    .await?;
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    refresh.abort();
    let _ = refresh.await;
    let finishing = async {
        if updates.is_pending() {
            updates.drain_sessions().await?;
        }
        engine.runtime.shutdown_hardware().await;
        engine.runtime.shutdown_credentials().await;
        engine.runtime.shutdown_egress().await;
        engine.runtime.shutdown_services().await;
        engine.runtime.shutdown_mount_workers().await?;
        serving?;
        if updates.is_pending() {
            engine.runtime.shutdown_captures().await?;
            engine.runtime.drain_credential_observations().await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let result = if updates.is_pending() {
        match tokio::time::timeout(std::time::Duration::from_secs(60), finishing).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!(
                "server workers did not stop before the update deadline"
            )),
        }
    } else {
        finishing.await
    };
    if let Err(error) = result {
        firemage_engine::UpdateJournal::fail_before_restart(
            &engine.config().data_dir(),
            &error.to_string(),
        )?;
        return Err(error);
    }
    if let Some(install) = updates.take() {
        let result = install.execute(&engine).await;
        if let Err(error) = &result {
            firemage_engine::UpdateJournal::fail_before_restart(
                &engine.config().data_dir(),
                &error.to_string(),
            )?;
        }
        return result;
    }
    tracing::info!("shutdown finished");
    Ok(())
}
