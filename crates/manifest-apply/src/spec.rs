/// Compares a stored JSON spec with the proposed one structurally, so key order and
/// formatting never count as a change.
pub(crate) fn is_same<T: serde::Serialize>(stored: &str, input: &T) -> bool {
    serde_json::from_str::<serde_json::Value>(stored).ok() == serde_json::to_value(input).ok()
}
