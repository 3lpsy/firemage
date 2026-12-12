use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// Hardware variables for a guest: `Some` sets a name, `None` unsets it.
pub(crate) type Overlay = BTreeMap<String, Option<String>>;
/// A VMM process: pid and start time.
pub(crate) type Identity = (i32, String);

const FIRST_RETRY: Duration = Duration::from_secs(10);
const LAST_RETRY: Duration = Duration::from_secs(300);

/// What each VMM's guest helper is known to hold, the overlay each pending boot carries and
/// which VMs have a push in flight.
#[derive(Default)]
pub(crate) struct Deliveries {
    boots: BTreeMap<String, Overlay>,
    known: BTreeMap<String, Delivery>,
    pub(super) running: BTreeSet<String>,
    pub(super) rerun: BTreeSet<String>,
}

#[derive(Default)]
struct Delivery {
    identity: Option<Identity>,
    values: Option<Overlay>,
    failures: u32,
    retry_at: Option<Instant>,
}

impl Deliveries {
    /// Whether the helper of `identity` may hold something other than `desired` and a push
    /// is allowed now; `force` skips the failure backoff.
    pub(crate) fn is_push_due(
        &mut self,
        id: &str,
        identity: &Identity,
        desired: &Overlay,
        now: Instant,
        force: bool,
    ) -> bool {
        let delivery = self.current(id, identity);
        // A new VMM with nothing to send has nothing to correct: no port was ever reserved.
        if delivery.values.is_none() && desired.is_empty() {
            delivery.values = Some(Overlay::new());
        }
        delivery.values.as_ref() != Some(desired)
            && (force || delivery.retry_at.is_none_or(|at| now >= at))
    }

    pub(crate) fn delivered(&mut self, id: &str, identity: &Identity, values: Overlay) {
        *self.current(id, identity) = Delivery {
            identity: Some(identity.clone()),
            values: Some(values),
            ..Default::default()
        };
    }

    /// Backs off from 10 s, doubling to 5 min. True on the first failure of this VMM.
    pub(crate) fn failed(&mut self, id: &str, identity: &Identity, now: Instant) -> bool {
        let delivery = self.current(id, identity);
        let delay = FIRST_RETRY
            .saturating_mul(1 << delivery.failures.min(5))
            .min(LAST_RETRY);
        delivery.failures = delivery.failures.saturating_add(1);
        delivery.retry_at = Some(now + delay);
        delivery.failures == 1
    }

    /// The overlay a just-built seed carries; `adopt_boot` ties it to the VMM that boots it.
    pub(crate) fn seed_boot(&mut self, id: &str, values: Overlay) {
        self.boots.insert(id.to_owned(), values);
    }

    pub(crate) fn adopt_boot(&mut self, id: &str, identity: &Identity) {
        if let Some(values) = self.boots.remove(id) {
            self.delivered(id, identity, values);
        }
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.boots.remove(id);
        self.known.remove(id);
    }

    // The record for `identity`; another VMM's record means nothing is known yet.
    fn current(&mut self, id: &str, identity: &Identity) -> &mut Delivery {
        let delivery = self.known.entry(id.to_owned()).or_default();
        if delivery.identity.as_ref() != Some(identity) {
            *delivery = Delivery {
                identity: Some(identity.clone()),
                ..Default::default()
            };
        }
        delivery
    }
}
