//! Trusted cgroup v2 access and setup of the delegated parents Firemage's workers live in.
mod control;
mod parent;
mod plan;

pub use control::{ROOT, ensure_relative, ensure_trusted, open, open_path, open_root, text, write};
pub use parent::{ensure_parent, plan_parent};
pub use plan::{
    Controller, Level, Observed, ParentPlan, PlanStep, SERVICE_CONTROLLERS, decide,
    ensure_unrelated,
};

#[cfg(test)]
mod tests;
