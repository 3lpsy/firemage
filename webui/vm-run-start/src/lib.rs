//! "Start with overrides" dialog for Job VMs: tabbed per-run userdata, environment, resource,
//! command, metadata and monitoring changes posted as `{"action":"start","overrides":{...}}`.
mod environment;
mod overrides;
mod tabs;
mod userdata;

mod view;
pub use view::*;
