use super::observation::{BATCH_SCHEMA, validate_batch_observation};
use crate::error::{Failure, Outcome};
use crate::jsonio::is_keyed_by;
use serde_json::Value;

/// The live heartbeat view: schema, bounded reasons and at most two valid process observations.
pub fn validate_batch_live(value: &Value, now: Option<u64>) -> Outcome<()> {
    let object = value
        .as_object()
        .filter(|object| is_keyed_by(object, &["schema", "status", "processes", "reasons"]));
    let valid = object.is_some_and(|object| {
        object["schema"] == BATCH_SCHEMA
            && matches!(
                object["status"].as_str(),
                Some("collecting" | "complete" | "incomplete")
            )
            && object["processes"]
                .as_array()
                .is_some_and(|list| list.len() <= 2)
            && object["reasons"].as_array().is_some_and(|reasons| {
                reasons.len() <= 8
                    && reasons.iter().all(|reason| {
                        reason
                            .as_str()
                            .is_some_and(|text| text.chars().count() <= 256)
                    })
            })
    });
    if !valid {
        return Err(Failure::failed("invalid live batch attribution"));
    }
    value["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .try_for_each(|observation| validate_batch_observation(observation, now))
}
