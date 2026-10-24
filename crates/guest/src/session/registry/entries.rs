use super::{
    attachment::Attachment,
    main::MainSlot,
    session::Session,
    table::{Entry, Registry},
    tombstone::Tombstone,
};
use std::sync::Arc;

/// Where owner threads publish, release and retire their named entries.
impl Registry {
    /// Publishes a started session under its reserved name.
    pub(super) fn publish(&self, session: Arc<Session>) {
        let name = session.name.clone().expect("named session");
        self.lock().named.insert(name, Entry::Running(session));
    }

    /// Frees `name` while it is still starting (`session` is `None`) or held by `session`.
    pub(super) fn release(&self, name: &str, session: Option<&Arc<Session>>) {
        let mut entries = self.lock();
        let is_held = match (entries.named.get(name), session) {
            (Some(Entry::Starting), None) => true,
            (Some(Entry::Running(running)), Some(session)) => Arc::ptr_eq(running, session),
            _ => false,
        };
        if is_held {
            entries.named.remove(name);
        }
    }

    #[cfg(test)]
    pub(super) fn reserve_starting(&self, name: &str) {
        self.lock().named.insert(name.into(), Entry::Starting);
    }

    #[cfg(test)]
    pub(super) fn is_named(&self, name: &str) -> bool {
        self.lock().named.contains_key(name)
    }

    #[cfg(test)]
    pub(super) fn running(&self, name: &str) -> Option<Arc<Session>> {
        match self.lock().named.get(name) {
            Some(Entry::Running(session)) => Some(session.clone()),
            _ => None,
        }
    }

    /// Ends a named session's owner: keeps the tombstone in its place or removes the entry. Any
    /// attachment that arrived meanwhile is returned instead, and the owner carries on.
    pub(super) fn retire(
        &self,
        session: &Session,
        tombstone: impl FnOnce() -> Option<Tombstone>,
    ) -> Vec<Attachment> {
        let mut entries = self.lock();
        let pending = std::mem::take(&mut session.shared().pending);
        if !pending.is_empty() {
            return pending;
        }
        let tombstone = tombstone().map(Arc::new);
        if session.is_main() {
            entries.main = tombstone.map_or(MainSlot::Lost, MainSlot::Exited);
            return Vec::new();
        }
        let name = session.name.clone().expect("named session");
        match tombstone {
            Some(tombstone) => drop(entries.named.insert(name, Entry::Exited(tombstone))),
            None => drop(entries.named.remove(&name)),
        }
        Vec::new()
    }
}
