use super::lock_states;
use std::collections::BTreeMap;

pub(crate) fn counter_offset(id: &str) -> anyhow::Result<BTreeMap<String, crate::Counter>> {
    Ok(lock_states()?
        .get(id)
        .map(|state| state.counters.clone())
        .unwrap_or_default())
}
pub(crate) fn bank_counters(
    id: &str,
    reading: BTreeMap<String, crate::Counter>,
) -> anyhow::Result<()> {
    if let Some(state) = lock_states()?.get_mut(id) {
        crate::counters::add_counters(&mut state.counters, reading);
    }
    Ok(())
}
pub(crate) fn is_monitored(id: &str) -> anyhow::Result<bool> {
    Ok(lock_states()?
        .get(id)
        .is_some_and(|state| state.context.monitor.is_some()))
}
