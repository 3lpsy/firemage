use std::cell::Cell;

thread_local! {
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

/// Invalidate responses from requests made before a session change.
pub fn advance_session() {
    GENERATION.with(|generation| generation.set(generation.get().wrapping_add(1)));
}
pub(crate) fn generation() -> u64 {
    GENERATION.get()
}
pub(crate) fn is_current(request_generation: u64) -> bool {
    generation() == request_generation
}

#[cfg(test)]
#[path = "tests/session_tests.rs"]
mod tests;
