use crate::WorkerConfig;
use std::{
    io,
    os::{fd::AsRawFd, unix::net::UnixDatagram},
    process::Child,
};

pub(crate) fn launch(
    config: &WorkerConfig,
    channel: &UnixDatagram,
    listener: Option<&std::net::TcpListener>,
) -> io::Result<WorkerProcess> {
    let cgroup = crate::cgroup::Cgroup::prepare(&config.resources)?;
    let process = firemage_worker_sandbox::launch(
        &firemage_worker_sandbox::LaunchConfig {
            uid: config.uid,
            gid: config.gid,
            program: firemage_worker_sandbox::WorkerProgram::ServiceMap,
            cgroup_fd: cgroup.as_ref().map(|group| group.procs.as_raw_fd()),
            label: firemage_logging::WorkerLabel {
                kind: "service",
                id: config.generation.to_string(),
            },
        },
        channel,
        listener,
    )?;
    Ok(WorkerProcess {
        process,
        _cgroup: cgroup,
    })
}
pub(crate) struct WorkerProcess {
    process: firemage_worker_sandbox::WorkerProcess,
    _cgroup: Option<crate::cgroup::Cgroup>,
}
impl WorkerProcess {
    #[cfg(test)]
    pub(crate) fn fixture(child: Child) -> Self {
        Self {
            process: firemage_worker_sandbox::WorkerProcess { child, relay: None },
            _cgroup: None,
        }
    }

    pub(crate) async fn report_exit(&mut self, is_requested: bool) {
        self.process.report_exit(is_requested).await;
    }
}
impl std::ops::Deref for WorkerProcess {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.process.child
    }
}
impl std::ops::DerefMut for WorkerProcess {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.process.child
    }
}
