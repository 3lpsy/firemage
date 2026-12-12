use firemage_egress_policy::UpstreamProxy;
use firemage_wire::{UdpCapability, UdpCapabilityState};
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Default)]
pub(crate) struct Checks(Mutex<BTreeMap<String, (String, UdpCapability)>>);
fn signature(proxy: &UpstreamProxy) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(&proxy.url, &proxy.username, &proxy.password, &proxy.udp))
                .unwrap_or_default()
        )
    )
}
impl Checks {
    pub fn record(&self, id: &str, proxy: &UpstreamProxy, available: bool) {
        let Ok(mut checks) = self.0.lock() else {
            return;
        };
        if checks.len() >= 256
            && !checks.contains_key(id)
            && let Some(first) = checks.keys().next().cloned()
        {
            checks.remove(&first);
        }
        checks.insert(
            id.into(),
            (
                signature(proxy),
                UdpCapability {
                    state: if available {
                        UdpCapabilityState::Available
                    } else {
                        UdpCapabilityState::Unavailable
                    },
                    checked_at_ms: Some(crate::sink::now_ms()),
                },
            ),
        );
    }
    pub fn get(&self, id: &str, proxy: &UpstreamProxy) -> UdpCapability {
        if proxy.udp.is_none() {
            return UdpCapability {
                state: UdpCapabilityState::Disabled,
                checked_at_ms: None,
            };
        }
        let Ok(checks) = self.0.lock() else {
            return UdpCapability::default();
        };
        checks
            .get(id)
            .filter(|(stamp, _)| *stamp == signature(proxy))
            .map(|(_, check)| check.clone())
            .unwrap_or_default()
    }
}
