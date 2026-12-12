use crate::WorkerProcess;
use crate::launch::launch_inner;
use std::{io, os::unix::net::UnixDatagram};

pub fn launch(
    config: &crate::LaunchConfig,
    channel: &UnixDatagram,
    listener: Option<&std::net::TcpListener>,
) -> io::Result<WorkerProcess> {
    traced(|| launch_inner(config, channel, listener, None))
}

pub fn launch_private_bus(
    config: &crate::LaunchConfig,
    channel: &UnixDatagram,
    bus_config: &str,
) -> io::Result<WorkerProcess> {
    traced(|| {
        let bus = crate::private_bus::PrivateBus::prepare(bus_config, config.uid, config.gid)?;
        launch_inner(config, channel, None, Some(bus))
    })
}

/// A `worker.spawn` unit when the launch belongs to a trace; a root span alone says nothing.
fn traced(launch: impl FnOnce() -> io::Result<WorkerProcess>) -> io::Result<WorkerProcess> {
    if firemage_trace_context::current_identity().is_none() {
        return launch();
    }
    firemage_trace_context::Unit::new(firemage_trace_context::Operation::WorkerSpawn)
        .run_blocking(launch)
}
