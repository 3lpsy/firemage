//! The vocabulary of traced units and the context that carries them. No provider is installed
//! here; `firemage-telemetry` decides at runtime whether spans go anywhere.

#[cfg(feature = "capture")]
mod capture;
mod closing;
mod identity;
mod note;
mod operation;
mod outbound;
mod parent;
mod query;
mod statements;
mod unit;

#[cfg(test)]
mod tests;

#[cfg(feature = "capture")]
pub use capture::{CapturedSpan, captured_spans};
pub use closing::{set_slow_outbound_threshold, slow_outbound_threshold};
pub use identity::{TraceIdentity, current_identity};
pub use note::{ACTOR_ATTRIBUTE, MOUNT_ATTRIBUTE, VM_ATTRIBUTE, is_plain_id, note_actor, note_vm};
pub use operation::{Operation, SCOPE};
pub use outbound::{
    DESTINATION_ATTRIBUTE, EXIT_CODE_ATTRIBUTE, ITEMS_ATTRIBUTE, MAX_ITEMS, MAX_RESENDS,
    RESEND_ATTRIBUTE, STATUS_ATTRIBUTE, note_exit_code, note_peer, note_resends, note_status,
    note_upstream_code, traceparent,
};
pub use parent::{parent, parse_parent};
pub use query::{DATABASE_QUERY, database_query, set_slow_query_threshold, slow_query_threshold};
pub use statements::{STATEMENTS_ATTRIBUTE, Statements, count_statements, note_statements};
pub use unit::{
    JOB_ATTRIBUTE, Unit, in_current_context, in_current_context_blocking, operation,
    operation_result,
};
