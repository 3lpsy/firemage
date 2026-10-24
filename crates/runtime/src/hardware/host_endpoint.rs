use super::state::Backends;
use crate::Runtime;
use firemage_wire::{HardwareHostEndpoint, HardwareMethod, HardwareValueSource};

impl Runtime {
    /// The administrator view of a socket backend: its path, the accepted peer and adapters,
    /// and why the last connection failed. Other users never receive it.
    pub(super) fn hardware_host_endpoint(
        &self,
        backends: &Backends,
        method: HardwareMethod,
    ) -> Option<HardwareHostEndpoint> {
        let config = self.config.hardware.as_ref()?;
        let reserved = self.config.reserved_peers();
        let (endpoint, watcher_error) = match method {
            HardwareMethod::Usbmuxd => (
                config.usbmuxd_endpoint(&reserved)?,
                backends.usbmuxd.as_ref().and_then(|w| w.last_error()),
            ),
            HardwareMethod::Bluetooth => (
                config.bluetooth_endpoint(&reserved)?,
                backends
                    .bluetooth
                    .as_ref()
                    .and_then(|w| w.unavailable_reason())
                    .map(str::to_owned),
            ),
            _ => return None,
        };
        let (adapters, adapters_source) = if method == HardwareMethod::Bluetooth {
            match config.bluetooth.as_ref().and_then(|b| b.adapters.clone()) {
                Some(adapters) => (Some(adapters), Some(HardwareValueSource::Configured)),
                None => (
                    backends
                        .bluetooth
                        .as_ref()
                        .and_then(|w| w.adapter_addresses().ok()),
                    Some(HardwareValueSource::Discovered),
                ),
            }
        } else {
            (None, None)
        };
        let observation = firemage_unix_tunnel::observe_endpoint(&endpoint);
        Some(HardwareHostEndpoint {
            socket: endpoint.path.display().to_string(),
            peer_uid: firemage_unix_tunnel::accepted_peer(&endpoint).map(|peer| peer.uid),
            peer_uid_source: if endpoint.peer_uid.is_some() {
                HardwareValueSource::Configured
            } else {
                HardwareValueSource::Discovered
            },
            adapters,
            adapters_source,
            error: firemage_unix_tunnel::last_failure(&endpoint.path)
                .or(observation.error)
                .or(watcher_error),
        })
    }
}

#[cfg(test)]
#[path = "tests/host_endpoint_tests.rs"]
mod tests;
