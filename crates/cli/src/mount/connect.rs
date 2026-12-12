#![allow(unsafe_code)]
use firemage_cli_support::backend::Backend;
use std::{os::unix::fs::MetadataExt, path::PathBuf, time::Duration};

pub struct Options {
    pub root: PathBuf,
    pub state: Option<PathBuf>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub rebind: bool,
}

pub async fn connect(backend: &Backend, id: &str, options: Options) -> anyhow::Result<()> {
    let Options {
        root,
        state,
        uid,
        gid,
        mut rebind,
    } = options;
    let client = backend.remote_only("mount connect")?;
    let root = std::fs::canonicalize(root)?;
    anyhow::ensure!(
        root.is_dir() && root != std::path::Path::new("/"),
        "mount root must be a non-root directory"
    );
    let metadata = std::fs::metadata(&root)?;
    let identity = (metadata.dev(), metadata.ino());
    let uid = uid.unwrap_or_else(|| unsafe { libc::geteuid() });
    let gid = gid.unwrap_or_else(|| unsafe { libc::getegid() });
    anyhow::ensure!(
        uid > 0 && gid > 0,
        "root clients must select a non-root --uid and --gid for the mount worker"
    );
    let state = state.unwrap_or_else(|| {
        firemage_config::default_path()
            .with_file_name("mount-state")
            .join(id)
    });
    std::fs::create_dir_all(&state)?;
    let state = std::fs::canonicalize(state)?;
    anyhow::ensure!(
        !state.starts_with(&root) && !root.starts_with(&state),
        "mount state must be outside the synchronized directory"
    );
    let source_identity = super::source_identity::ensure(&state, identity)?;
    let interrupt = tokio::signal::ctrl_c();
    tokio::pin!(interrupt);
    loop {
        let connected = async {
            let catalog = backend.catalog_mount(id).await?;
            let firemage_wire::MountSource::Remote { endpoint_id } = &catalog.definition.source
            else {
                anyhow::bail!("mount connect requires a remote directory source");
            };
            let binding = endpoint_id.clone();
            let mut definition = catalog.definition;
            definition.permissions.uid = Some(uid);
            definition.permissions.gid = Some(gid);
            let channel = client
                .mount_channel(id, &source_identity, rebind, catalog.revision)
                .await?;
            let epoch = channel.epoch;
            let (local, worker_stream) = std::os::unix::net::UnixStream::pair()?;
            let config = firemage_mount_worker::WorkerConfig {
                pending_ignores: Vec::new(),
                address_space_mib: firemage_mount_worker::DEFAULT_ADDRESS_SPACE_MIB,
                definition,
                state_dir: state.clone(),
                local_root: Some(root.clone()),
                local_identity: Some(identity),
            };
            let worker = async {
                tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                    let mut worker = firemage_mount_worker::WorkerHandle::spawn(config)?;
                    worker.serve_endpoint(worker_stream, binding, epoch)?;
                    Ok(worker)
                })
                .await?
            };
            // Only the first connection rebinds; reconnects present the accepted identity.
            rebind = false;
            eprintln!("Mount connected. Press Ctrl-C to disconnect.");
            let (_worker, ()) = tokio::try_join!(worker, channel.relay(local))?;
            anyhow::Ok(())
        };
        tokio::select! {
            result = connected => {
                if let Err(error) = result { eprintln!("Mount disconnected: {error}"); }
            }
            _ = &mut interrupt => return Ok(()),
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => {},
            _ = &mut interrupt => return Ok(()),
        }
    }
}
