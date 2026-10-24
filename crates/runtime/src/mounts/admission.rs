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
        anyhow::ensure!(
            !pending.contains(id) && live.saturating_add(pending.len()) < limit,
            "mount worker limit reached"
        );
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
mod tests {
    use super::*;
    #[test]
    fn unpublished_workers_count_toward_limit_and_failed_admission_releases_its_slot() {
        let ids = Reservations::default();
        let a = Reservation::reserve(ids.clone(), "a", 1, 3).unwrap();
        let b = Reservation::reserve(ids.clone(), "b", 1, 3).unwrap();
        assert!(Reservation::reserve(ids.clone(), "c", 1, 3).is_err());
        assert!(Reservation::reserve(ids.clone(), "a", 0, 3).is_err());
        drop(a);
        let _c = Reservation::reserve(ids.clone(), "c", 1, 3).unwrap();
        assert!(ids.lock().unwrap().contains("b"));
        drop(b);
    }
}
