use crate::error::{Failure, Outcome};
use crate::matrix::Case;
use crate::scenarios::observed_sync;
use crate::session::{Measure, Session};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;

/// Real interruptions without fault hooks; returns recorded evidence, or null to name the variant.
pub fn interruption(
    session: &mut Session,
    case: &Case,
    samples: &mut Vec<Value>,
) -> Outcome<Value> {
    match case.variant {
        "yield" | "cancel" => {
            let (argument, expected) = if case.variant == "yield" {
                ("yield_after_ms", "yielded")
            } else {
                ("cancel_after_ms", "canceled")
            };
            let interrupted = session.measured(Measure {
                allow_error: true,
                extra: json!({argument: 5}),
                ..Measure::default()
            })?;
            samples.push(interrupted.clone());
            if interrupted["probe"]["ok"] == true {
                return Err(Failure::failed(
                    "synchronization completed before the requested interruption",
                ));
            }
            if interrupted["probe"]["interruption"] != expected {
                return Err(Failure::failed(
                    "the intended typed interruption was not observed",
                ));
            }
        }
        "source-disconnect" => {
            session.require(&["async"])?;
            let operation = session.start(0, 300_000, None)?;
            session.request("disconnect_source", json!({}), false, 600.0)?;
            let outcome = session.request(
                "poll",
                json!({"operation_id": operation}),
                false,
                600.0,
            )?["result"]
                .clone();
            let status = session.request("status", json!({}), false, 600.0)?;
            // Only an explicit false proves the disconnection; a missing field does not.
            if status["result"]["worker"]["source_connected"] != false {
                return Err(Failure::failed("source disconnection was not observed"));
            }
            if outcome["done"] == true && outcome["outcome"]["ok"] == true {
                return Err(Failure::failed(
                    "source operation completed before disconnection",
                ));
            }
            session.request("restore_source", json!({}), false, 600.0)?;
            samples.push(json!({"disconnect_outcome": outcome}));
        }
        "endpoint-restart" => {
            samples.push(observed_sync(session, 0, None, json!({}))?);
            session.request("reconnect", json!({"attachment": 0}), false, 600.0)?;
        }
        "enospc" => return enospc(session, samples),
        other => return Err(Failure::failed(other.to_owned())),
    }
    Ok(Value::Null)
}

/// Fills the bounded private state filesystem, then requires the sync to fail on it.
fn enospc(session: &mut Session, samples: &mut Vec<Value>) -> Outcome<Value> {
    const BUDGET: u64 = 32 * 1024 * 1024;
    let filler = session.root.join("state").join("bounded-fill");
    let outcome = (|| -> Outcome<Value> {
        let mut output = fs::File::create(&filler)?;
        let block = vec![0u8; 65536];
        let mut filled = 0u64;
        loop {
            match output.write(&block) {
                Ok(written) => filled += written as u64,
                Err(error) if error.raw_os_error() == Some(libc::ENOSPC) => break,
                Err(error) => return Err(error.into()),
            }
            if filled > BUDGET {
                return Err(Failure::failed(
                    "scratch fill exceeded its mounted filesystem budget",
                ));
            }
        }
        let failed = session.measured(Measure {
            allow_error: true,
            ..Measure::default()
        })?;
        samples.push(failed.clone());
        if failed["probe"]["ok"] == true {
            return Err(Failure::failed(
                "full private scratch did not interrupt synchronization",
            ));
        }
        Ok(json!({"kind": "ENOSPC", "fill_bytes": filled, "filesystem_bytes": BUDGET}))
    })();
    let _ = fs::remove_file(&filler);
    outcome
}
