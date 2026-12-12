use super::{BluetoothTarget, HostBluetoothBackend, activation::Activation, leases::Scan};
use crate::HardwareFence;
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};
use uuid::Uuid;
use zbus::zvariant::Value;
impl HostBluetoothBackend {
    pub(super) async fn scan(
        &self,
        authority: Uuid,
        target: &BluetoothTarget,
        enabled: bool,
        fence: Option<&HardwareFence>,
    ) -> Result<()> {
        self.ensure_current(target)?;
        self.retire();
        if enabled {
            let first = !self.leases()?.scans.contains_key(&target.id);
            if first {
                let mut activation = Activation::new(self);
                let result = async {
                    self.call(
                        target,
                        "SetDiscoveryFilter",
                        &(HashMap::from([("Transport", Value::from("le"))]),),
                        fence,
                    )
                    .await?;
                    self.call(target, "StartDiscovery", &(), fence).await?;
                    anyhow::Ok(())
                }
                .await;
                if let Err(error) = result {
                    activation.rejected(&error);
                    return Err(error);
                }
                self.leases()?.scans.insert(
                    target.id,
                    Scan {
                        target: target.clone(),
                        owners: BTreeMap::from([(
                            authority,
                            tokio::time::Instant::now() + Duration::from_secs(30),
                        )]),
                    },
                );
                activation.commit();
            }
            self.leases()?
                .scans
                .get_mut(&target.id)
                .ok_or_else(|| anyhow::anyhow!("Bluetooth discovery expired"))?
                .owners
                .insert(
                    authority,
                    tokio::time::Instant::now() + Duration::from_secs(30),
                );
        } else {
            let last = {
                let mut leases = self.leases()?;
                leases.scans.get_mut(&target.id).is_some_and(|lease| {
                    lease.owners.remove(&authority).is_some() && lease.owners.is_empty()
                })
            };
            if last {
                self.leases()?.scans.remove(&target.id);
                let mut activation = Activation::new(self);
                self.call(target, "StopDiscovery", &(), fence).await?;
                activation.commit();
            }
        }
        Ok(())
    }
    pub async fn discover(&self, authority: Uuid, adapters: &[String]) -> Result<()> {
        let _operation = self.operations.lock().await;
        for path in adapters {
            let target = BluetoothTarget::resolve(
                &*self
                    .inventory
                    .read()
                    .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?,
                path,
            )?;
            self.scan(authority, &target, true, None).await?;
        }
        Ok(())
    }
    pub async fn expire(&self) {
        let _operation = self.operations.lock().await;
        self.retire();
        let expired = {
            let Ok(mut leases) = self.leases.lock() else {
                return;
            };
            let now = tokio::time::Instant::now();
            let mut expired = Vec::new();
            leases.scans.retain(|_, lease| {
                lease.owners.retain(|_, deadline| *deadline > now);
                if lease.owners.is_empty() {
                    expired.push(lease.target.clone());
                    false
                } else {
                    true
                }
            });
            expired
        };
        for target in expired {
            if self.ensure_current(&target).is_err() {
                continue;
            }
            let mut activation = Activation::new(self);
            if self
                .call(&target, "StopDiscovery", &(), None)
                .await
                .is_err()
            {
                self.revoke();
                break;
            }
            activation.commit();
        }
    }
}
