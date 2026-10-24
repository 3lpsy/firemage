mod cancellation;
mod commands;
mod teardown;
pub use cancellation::WorkerCancellation;
mod control;
mod exit;
mod handle;
mod launch;
mod launch_aliases;
mod local_root;
mod security;
mod service;
mod service_loop;
mod source;
mod state;
pub use control::{AttachmentState, WorkerStatus};
pub use exit::WorkerExited;
pub use handle::*;

#[cfg(test)]
mod tests;

mod actor_state;
mod periodic;
mod pump;
pub use actor_state::{CommandResult, SyncResult};

mod client;
mod deferred;
pub use deferred::{AdmissionDeferred, AdmissionReason, is_admission_deferred};
mod client_commands;
pub use client::WorkerClient;

mod actor;
mod failure;
mod health;
mod retirement;
pub use failure::{FailureKind, WorkerFailure};
mod inherited;
mod managed;
pub use inherited::run_inherited;

mod launch_control;
mod request;
pub use launch_control::LaunchControl;

mod diagnostic_watch;
mod diagnostics;
