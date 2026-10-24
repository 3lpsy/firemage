use crate::Runtime;
use firemage_wire::{Kernel, Page, PageQuery};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub(crate) type Inventory = Arc<Mutex<Option<(Instant, Vec<Kernel>)>>>;

impl Runtime {
    // Callers hold the kernels lock; only directory metadata is cached, never VM references.
    pub(crate) async fn kernel_files(&self, refresh: bool) -> anyhow::Result<Vec<Kernel>> {
        let mut cached = self.kernel_inventory.lock().await;
        if !refresh
            && let Some((at, values)) = cached.as_ref()
            && at.elapsed() < Duration::from_secs(30)
        {
            return Ok(values.clone());
        }
        let path = self.config.kernel_dir();
        let values =
            crate::spawn_blocking_operation(move || firemage_kernels::Catalog::open(&path)?.list())
                .await??;
        *cached = Some((Instant::now(), values.clone()));
        Ok(values)
    }
    pub async fn kernels_page(&self, query: &PageQuery) -> anyhow::Result<Page<Kernel>> {
        query.validate()?;
        let _guard = self.lock("kernels").await;
        let files = self.kernel_files(query.refresh).await?;
        let resource_total = files.len() as u64;
        let mut items = self.describe_kernels(files).await?;
        let search = query.search.to_lowercase();
        items.retain(|row| {
            row.name.to_lowercase().contains(&search)
                || row
                    .alias
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&search)
        });
        items.sort_by(|a, b| a.name.cmp(&b.name));
        let total = items.len() as u64;
        let items = items
            .into_iter()
            .skip(query.offset(total) as usize)
            .take(query.per_page as usize)
            .collect();
        Ok(Page::new(items, total, resource_total, query))
    }
}
