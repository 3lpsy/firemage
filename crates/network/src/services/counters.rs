use super::states;
use std::collections::BTreeMap;

pub(crate) fn counter_offset(id: &str) -> BTreeMap<String, crate::Counter> {
    states()
        .lock()
        .expect("service network state")
        .get(id)
        .map(|state| state.counters.clone())
        .unwrap_or_default()
}
pub(crate) fn bank_counters(id: &str, reading: BTreeMap<String, crate::Counter>) {
    if let Some(state) = states().lock().expect("service network state").get_mut(id) {
        crate::counters::add_counters(&mut state.counters, reading);
    }
}
pub(crate) fn is_monitored(id: &str) -> bool {
    states()
        .lock()
        .expect("service network state")
        .get(id)
        .is_some_and(|state| state.context.monitor.is_some())
}
