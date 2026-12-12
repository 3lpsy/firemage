use super::{freeze, initialize, is_frozen, ready, registry::Registry};
use firemage_mount_protocol::BarrierAction;
use firemage_mount_types::GuestAttachmentConfig;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::{Arc, Mutex, atomic::Ordering},
};

pub fn serve(path: &Path) -> io::Result<()> {
    firemage_guest_workload::ensure_root()?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    let definitions: Vec<GuestAttachmentConfig> = firemage_guest_control_protocol::decode(&bytes)?;
    if definitions.is_empty() {
        return Err(io::Error::other("invalid mount attachment count"));
    }
    super::audit::load(path);
    let registry = Registry::new()?;
    registry.replace(
        definitions
            .into_iter()
            .map(|config| firemage_guest_control_protocol::Binding {
                generation: 1,
                config,
            })
            .collect(),
    )?;
    initialize()?;
    super::flush::watch(registry.clone());
    serve_registry(firemage_mount_protocol::PORT, registry)
}

pub(super) fn serve_registry(port: u32, registry: Arc<Registry>) -> io::Result<()> {
    let listener = firemage_guest_session::listener::Listener::bind(port, 128)?;
    serve_listener(listener, registry)
}

pub(crate) fn serve_listener(
    listener: firemage_guest_session::listener::Listener,
    registry: Arc<Registry>,
) -> io::Result<()> {
    listener.serve("mounts", None, move |socket, _permit| {
        let session = Mutex::new(None);
        let result = firemage_mount_protocol::serve_bound_with_timeout(
            socket,
            firemage_mount_types::Limits::default(),
            |id, epoch| {
                let binding = registry.get(id)?;
                let _gate = binding
                    .gate
                    .lock()
                    .map_err(|_| io::Error::other("mount binding lock failed"))?;
                if !binding.active.load(Ordering::Acquire) {
                    return Err(io::Error::other("mount binding was removed"));
                }
                binding
                    .epoch
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |previous| {
                        (epoch != previous && epoch != 0).then_some(epoch)
                    })
                    .map_err(|_| io::Error::other("stale mount session"))?;
                let endpoint = binding.endpoint()?;
                *session
                    .lock()
                    .map_err(|_| io::Error::other("mount session lock failed"))? =
                    Some((binding.clone(), epoch));
                Ok((
                    Box::new(super::endpoint::Fenced {
                        binding: binding.clone(),
                        epoch,
                        endpoint,
                        run: registry.run.get().cloned(),
                    }) as Box<dyn firemage_mount_sync::Endpoint>,
                    binding.definition.limits.clone(),
                ))
            },
            |action| {
                let selected = session
                    .lock()
                    .map_err(|_| io::Error::other("mount session lock failed"))?;
                let (binding, epoch) = selected
                    .as_ref()
                    .ok_or_else(|| io::Error::other("unbound mount session"))?;
                let _gate = binding
                    .gate
                    .lock()
                    .map_err(|_| io::Error::other("mount binding lock failed"))?;
                if !binding.active.load(Ordering::Acquire)
                    || binding.epoch.load(Ordering::Acquire) != *epoch
                {
                    return Err(io::Error::other("stale mount control"));
                }
                match action {
                    BarrierAction::Ready | BarrierAction::Freeze | BarrierAction::Thaw
                        if registry.run.get().is_some() =>
                    {
                        return Err(io::Error::other(
                            "managed mount lifecycle requires owned version 2 control",
                        ));
                    }
                    BarrierAction::Ready => {
                        freeze(false)?;
                        ready()?;
                    }
                    BarrierAction::Freeze => freeze(true)?,
                    BarrierAction::Thaw => freeze(false)?,
                    BarrierAction::StatusFrozen => {}
                }
                is_frozen()
            },
            firemage_mount_protocol::socket_timeout,
        );
        if let Some((binding, epoch)) = session
            .into_inner()
            .map_err(|_| io::Error::other("mount session lock failed"))?
            && binding.active.load(Ordering::Acquire)
            && binding.epoch.load(Ordering::Acquire) == epoch
            && let Some(run) = registry.run.get()
        {
            let _ = run.disconnected(&binding.definition.attachment.mount_id, epoch);
        }
        result
    })
}
