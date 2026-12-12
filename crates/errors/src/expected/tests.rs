use crate::{Expected, Kind};
use anyhow::Context;

fn checked(value: u8) -> anyhow::Result<u8> {
    crate::ensure_valid!(value < 10, "value {value} must be below 10");
    crate::ensure_state!(value != 5, "value is taken");
    Ok(value)
}

// The kind survives added context, which is how handlers see most runtime errors.
#[test]
fn the_kind_survives_context_and_keeps_its_message() {
    let invalid = checked(12).context("saving").unwrap_err();
    assert_eq!(Expected::kind_of(&invalid), Some(Kind::Invalid));
    assert_eq!(format!("{invalid:#}"), "saving: value 12 must be below 10");
    let conflict = checked(5).unwrap_err();
    assert_eq!(Expected::kind_of(&conflict), Some(Kind::Conflict));
    assert_eq!(Expected::kind_of(&anyhow::anyhow!("unplanned")), None);
}
