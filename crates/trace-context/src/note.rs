use opentelemetry::trace::TraceContextExt;
use opentelemetry::{Context, KeyValue};

/// The user a request acts for: an id, never a name.
pub const ACTOR_ATTRIBUTE: &str = "firemage.actor_id";
/// The VM a request or a unit addresses.
pub const VM_ATTRIBUTE: &str = "firemage.vm_id";
/// The mount a unit serves. Mounts are shared catalog objects, so this is no VM.
pub const MOUNT_ATTRIBUTE: &str = "firemage.mount_id";

/// Whether a value is an id and nothing else: short, and only letters, digits, `.`, `_`, `-`.
/// What does not pass is never attached to a span.
pub fn is_plain_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn note(key: &'static str, value: &str) {
    if is_plain_id(value) {
        let context = Context::current();
        context
            .span()
            .set_attribute(KeyValue::new(key, value.to_owned()));
    }
}

/// Names the actor on the request's span and its log lines (`user`). Call it where the
/// request's own `tracing` span is current: the identity extractor.
pub fn note_actor(user_id: &str) {
    tracing::Span::current().record("user", user_id);
    note(ACTOR_ATTRIBUTE, user_id);
}

/// Names the VM a request addresses, the same way (`vm`).
pub fn note_vm(vm_id: &str) {
    tracing::Span::current().record("vm", vm_id);
    note(VM_ATTRIBUTE, vm_id);
}
