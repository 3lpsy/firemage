use crate::Runtime;
use firemage_wire::{
    CatalogServiceMap, ServiceAttachments, ServiceMapCreate, ServiceMapDefinition,
    ServiceMapUpdate, Vm, VmSpec,
};

impl Runtime {
    pub async fn create_service_map(
        &self,
        owner: &str,
        input: ServiceMapCreate,
    ) -> anyhow::Result<CatalogServiceMap> {
        let (runtime, owner) = (self.clone(), owner.to_owned());

        crate::spawn_operation(async move { runtime.create_service_map_inner(&owner, input).await })
            .await?
    }
    async fn create_service_map_inner(
        &self,
        owner: &str,
        mut input: ServiceMapCreate,
    ) -> anyhow::Result<CatalogServiceMap> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        input
            .definition
            .normalize()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        super::references::ensure_service_names(&input.definition, None)?;
        self.validate_service_definition(owner, &input.definition)
            .await?;
        self.preflight_service_definition(owner, &input.definition)
            .await?;
        firemage_errors::ensure_state!(
            firemage_queries::service_maps_all(&self.db).await?.len()
                < self.config.service_map_policy().max_maps as usize,
            "host service map limit reached"
        );
        let mut vms = input
            .bindings
            .iter()
            .map(|binding| binding.vm_id.clone())
            .collect::<Vec<_>>();
        vms.sort();
        vms.dedup();
        let mut guards = Vec::new();
        let mut rows = Vec::new();
        for id in vms {
            guards.push(self.lock(&id).await);
            self.ensure_no_pending_update(&id)?;
            rows.push(firemage_queries::vm(&self.db, owner, &id).await?);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let journal =
            self.begin_catalog_update("services", &id, owner, String::new(), "1".into(), &rows)?;
        let commit =
            firemage_queries::insert_service_map_with_id(&self.db, owner, &id, &input).await;
        if let Err(error) = commit {
            self.finish_catalog_update(&journal)?;
            return Err(error);
        }
        self.apply_service_catalog_update(journal).await?;
        self.service_map(owner, &id).await
    }
    pub async fn update_service_map(
        &self,
        owner: &str,
        id: &str,
        input: ServiceMapUpdate,
    ) -> anyhow::Result<CatalogServiceMap> {
        let (runtime, owner) = (self.clone(), owner.to_owned());
        let id = id.to_owned();
        crate::spawn_operation(
            async move { runtime.update_service_map_inner(&owner, &id, input).await },
        )
        .await?
    }
    async fn update_service_map_inner(
        &self,
        owner: &str,
        id: &str,
        mut input: ServiceMapUpdate,
    ) -> anyhow::Result<CatalogServiceMap> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        let pending = self
            .pending_unbound_service_update(owner, id, input.revision)
            .await?;
        input
            .definition
            .normalize()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let stored = firemage_queries::service_map(&self.db, owner, id).await?;
        let stored: ServiceMapDefinition = serde_json::from_str(&stored.spec)?;
        super::references::ensure_service_names(&input.definition, Some(&stored))?;
        self.validate_service_definition(owner, &input.definition)
            .await?;
        self.preflight_service_definition(owner, &input.definition)
            .await?;
        let mut vms = firemage_queries::service_map_references(&self.db, owner, id)
            .await?
            .into_iter()
            .map(|binding| binding.vm_id)
            .collect::<Vec<_>>();
        vms.extend(
            input
                .bindings
                .iter()
                .flatten()
                .map(|binding| binding.vm_id.clone()),
        );
        vms.sort();
        vms.dedup();
        let mut guards = Vec::new();
        let mut rows = Vec::new();
        for id in vms {
            guards.push(self.lock(&id).await);
            self.ensure_no_pending_update(&id)?;
            rows.push(firemage_queries::vm(&self.db, owner, &id).await?);
        }
        let before = input.revision.to_string();
        let after = input
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("service revision exhausted"))?
            .to_string();
        let journal = if let Some(previous) = &pending {
            let _configuration = self.lock(&format!("service-map:{id}")).await;
            self.stop_service_map(id).await;
            self.advance_catalog_update(previous, before, after, &rows)?
        } else {
            self.begin_catalog_update("services", id, owner, before, after, &rows)?
        };
        if let Err(error) = firemage_queries::update_service_map(&self.db, owner, id, &input).await
        {
            if let Some(previous) = pending {
                self.save_catalog_update(&previous)?;
            } else {
                self.finish_catalog_update(&journal)?;
            }
            return Err(error);
        }
        self.apply_service_catalog_update(journal).await?;
        self.service_map(owner, id).await
    }
    pub async fn assign_services(
        &self,
        owner: &str,
        id: &str,
        input: ServiceAttachments,
    ) -> anyhow::Result<Vm> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        crate::spawn_operation(
            async move { runtime.assign_services_inner(&owner, &id, input).await },
        )
        .await?
    }
    async fn assign_services_inner(
        &self,
        owner: &str,
        id: &str,
        input: ServiceAttachments,
    ) -> anyhow::Result<Vm> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        let _mounts = self.lock("mount-catalog").await;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        if let Some(expected) = input.expected {
            firemage_errors::ensure_state!(
                expected == spec.services,
                "VM services changed; reload before saving"
            );
        }
        let previous = spec.services.clone();
        spec.services = input.services;
        let vm = self.update_locked(owner, id, spec).await?;
        let maps = previous
            .iter()
            .chain(vm.spec.services.iter())
            .map(|binding| binding.service_map_id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        for map in maps {
            self.reconcile_service_map(owner, &map).await?;
        }
        Ok(vm)
    }
}
