use super::{HardwareActor, state::Discovery};
use crate::HardwareBroker;
use anyhow::Context;
use firemage_wire::{HardwareDiscovery, HardwareMethod};

impl HardwareBroker<'_> {
    pub async fn start_hardware_discovery(
        &self,
        actor: &HardwareActor,
    ) -> anyhow::Result<HardwareDiscovery> {
        self.ensure_hardware_administrator(actor).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        let backend = self
            .hardware_backends()
            .await?
            .bluetooth
            .as_ref()
            .context("Bluetooth is disabled in host configuration")?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut discoveries = self.hardware.discoveries.lock().await;
        discoveries.retain(|_, value| value.expires_at_ms + 60_000 > now);
        anyhow::ensure!(
            discoveries.len() < 128
                && discoveries
                    .values()
                    .filter(|lease| lease.expires_at_ms > now)
                    .count()
                    < 16,
            "hardware discovery is busy"
        );
        let id = uuid::Uuid::new_v4();
        backend
            .discover(id)
            .await
            .map_err(|_| anyhow::anyhow!("Bluetooth discovery is unavailable"))?;
        let expires_at_ms = now + 30_000;
        discoveries.insert(
            id,
            Discovery {
                owner: actor.owner.clone(),
                expires_at_ms,
            },
        );
        drop(discoveries);
        let observations = self
            .hardware_observations()
            .await?
            .into_iter()
            .filter(|item| item.identity.method() == HardwareMethod::Bluetooth)
            .collect();
        Ok(HardwareDiscovery {
            id,
            expires_at_ms,
            observations,
        })
    }

    pub async fn hardware_discovery(
        &self,
        actor: &HardwareActor,
        id: &str,
    ) -> anyhow::Result<HardwareDiscovery> {
        self.ensure_hardware_administrator(actor).await?;
        let id = id.parse::<uuid::Uuid>()?;
        let discoveries = self.hardware.discoveries.lock().await;
        let lease = discoveries
            .get(&id)
            .filter(|lease| lease.owner == actor.owner)
            .ok_or(firemage_queries::NotFound("hardware discovery"))?;
        let expires_at_ms = lease.expires_at_ms;
        drop(discoveries);
        let observations = self
            .hardware_observations()
            .await?
            .into_iter()
            .filter(|item| item.identity.method() == HardwareMethod::Bluetooth)
            .collect();
        Ok(HardwareDiscovery {
            id,
            expires_at_ms,
            observations,
        })
    }

    pub async fn stop_hardware_discovery(
        &self,
        actor: &HardwareActor,
        id: &str,
    ) -> anyhow::Result<()> {
        self.ensure_hardware_administrator(actor).await?;
        let id = id.parse::<uuid::Uuid>()?;
        let mut discoveries = self.hardware.discoveries.lock().await;
        if let Some(lease) = discoveries.get(&id) {
            if lease.owner != actor.owner {
                return Err(firemage_queries::NotFound("hardware discovery").into());
            }
            discoveries.remove(&id);
        } else {
            return Ok(());
        }
        drop(discoveries);
        if let Some(backend) = self.hardware_backends().await?.bluetooth.as_ref() {
            backend.cancel_discovery(id).await;
        }
        Ok(())
    }
}
