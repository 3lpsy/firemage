mod empty;
mod extra;
mod populated;
mod vm;

pub use empty::{empty_routes, protected_paths};
pub use extra::{edge_states_routes, replace_route, vm_stopped_routes, web_shell_routes};
pub use populated::populated_routes;
pub use vm::populated_sse;
