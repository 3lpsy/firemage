use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};
pub(crate) type Reservations = Arc<Mutex<BTreeSet<String>>>;
pub(super) struct Reservation {
    ids: Reservations,
    id: String,
}
impl Reservation {
    /// Call while holding the registry lock; reservations count workers not yet published.
    pub fn reserve(ids: Reservations, id: &str, live: usize, limit: usize) -> anyhow::Result<Self> {
        let mut pending = ids
            .lock()
            .map_err(|_| anyhow::anyhow!("mount admission lock failed"))?;
        if pending.contains(id) || live.saturating_add(pending.len()) >= limit {
            return Err(firemage_errors::unavailable!("mount worker limit reached"));
        }
        pending.insert(id.into());
        drop(pending);
        Ok(Self { ids, id: id.into() })
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut ids) = self.ids.lock() {
            ids.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests;
