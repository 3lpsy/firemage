//! Shared full-page VM definition form and draft-only section editors.
mod draft;
mod egress;
mod extra_editor;
mod fields;
mod guest_agent;
mod guided;
mod kernel;
mod load;
mod machine;
mod merge;
mod network;
mod registry;
mod registry_fields;
mod sections;
mod spec;
mod state;
mod storage;
mod storage_connections;
mod subeditors;
mod tabs;
#[cfg(test)]
mod tests;
mod workload;

mod view;
pub use view::*;
