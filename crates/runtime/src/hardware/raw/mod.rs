mod attach;
mod cleanup;
mod feedback;
mod inventory;
mod journal;
mod lifecycle;
mod monitoring;
mod observer;
mod owners;
mod reaper;
mod recovery;
mod state;
mod validate;
mod workers;

pub(super) use inventory::matches_observation;
pub(super) use state::RawHardware;

#[cfg(test)]
mod tests;
