use super::case::Case;
use super::inventory::{GUEST_CASES, SHARDS, full_matrix, is_fault_point};
use super::modes::{Mode, Revision};
use super::shards::shard_inventory;
use crate::error::{Failure, Outcome};
use serde_json::{Value, json};

/// One expected report row: case, pair and revision.
pub type Row = (String, u64, &'static str);

/// The shard and optional case a run selects, with its mode and diagnostic revision.
#[derive(Clone, Debug)]
pub struct Selection {
    pub shard: String,
    pub case: String,
    pub mode: Mode,
    pub revision: Revision,
}

pub fn find_case(name: &str) -> Option<Case> {
    full_matrix().into_iter().find(|case| case.name == name)
}

pub fn selected_cases(shard: &str, case: &str) -> Outcome<Vec<String>> {
    if !SHARDS.contains(&shard) {
        return Err(Failure::failed(
            "Select an exact benchmark shard and case name",
        ));
    }
    let names = shard_inventory()?.remove(shard).unwrap_or_default();
    if !case.is_empty() && (shard == "guests" || !names.iter().any(|name| name == case)) {
        return Err(Failure::failed(
            "Benchmark case must belong to the selected engine shard",
        ));
    }
    Ok(if case.is_empty() {
        names
    } else {
        vec![case.to_owned()]
    })
}

/// Rows in their required order: paired cases alternate which revision runs first.
pub fn expected_records(shard: &str, case: &str) -> Outcome<Vec<Row>> {
    let selected = selected_cases(shard, case)?;
    let mut rows = Vec::new();
    for case in full_matrix()
        .into_iter()
        .filter(|case| selected.contains(&case.name))
    {
        if case.family == "recovery" && is_fault_point(case.variant) {
            rows.push((
                case.name.clone(),
                0,
                Revision::InstrumentedCandidate.as_str(),
            ));
            continue;
        }
        for pair in 0..case.pairs {
            let order = if pair.is_multiple_of(2) {
                ["baseline", "candidate"]
            } else {
                ["candidate", "baseline"]
            };
            rows.extend(order.map(|revision| (case.name.clone(), pair, revision)));
        }
    }
    Ok(rows)
}

impl Selection {
    /// Refuses any combination the reviewed matrix does not authorize.
    pub fn ensure_valid(&self) -> Outcome<()> {
        selected_cases(&self.shard, &self.case)?;
        match self.mode {
            Mode::WorkerMemory => {
                if (self.shard.as_str(), self.case.as_str(), self.revision)
                    != ("idle-b", "generated-sdk", Revision::Candidate)
                {
                    return Err(Failure::failed(
                        "Worker memory requires idle-b/generated-sdk/candidate",
                    ));
                }
            }
            Mode::Acceptance if self.revision != Revision::Candidate => {
                return Err(Failure::failed(
                    "Revision selection is only available for first-sync diagnostics",
                ));
            }
            Mode::Acceptance => {}
            Mode::FirstSync => {
                let case = find_case(&self.case);
                let regular = ["", "sdk", "duplicate", "nanoseconds", "whole-seconds"];
                let Some(case) = case.filter(|case| {
                    matches!(case.family, "bulk" | "idle") && regular.contains(&case.variant)
                }) else {
                    return Err(Failure::failed(
                        "First-sync requires one exact regular bulk or idle case",
                    ));
                };
                if self.revision == Revision::InstrumentedCandidate
                    && (!matches!(case.mode, "local" | "protocol") || case.attachments != 1)
                {
                    return Err(Failure::failed(
                        "Batch attribution requires one local or protocol attachment",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn records(&self) -> Outcome<Vec<Row>> {
        self.ensure_valid()?;
        if self.mode == Mode::Acceptance {
            return expected_records(&self.shard, &self.case);
        }
        Ok(vec![(self.case.clone(), 0, self.revision.as_str())])
    }

    pub fn coverage(&self) -> Outcome<Value> {
        let names = selected_cases(&self.shard, &self.case)?;
        let rows = expected_records(&self.shard, &self.case)?;
        let guests: Vec<&str> = if self.shard == "guests" {
            GUEST_CASES.to_vec()
        } else {
            vec![]
        };
        let mut metadata = json!({"required_cases": names, "expected_records": rows_value(&rows), "required_guest_cases": guests});
        if !self.case.is_empty() {
            let omitted: Vec<String> = shard_inventory()?[self.shard.as_str()]
                .iter()
                .filter(|name| !names.contains(name))
                .cloned()
                .collect();
            let object = metadata
                .as_object_mut()
                .ok_or_else(|| crate::error::Failure::failed("shard coverage is not an object"))?;
            object.insert("selection_schema".into(), json!("case-selection-v1"));
            object.insert("case".into(), json!(self.case));
            object.insert("scope".into(), json!("partial"));
            object.insert("complete".into(), json!(false));
            object.insert("omitted_cases".into(), json!(omitted));
            object.insert(
                "full_shard_engine_rows".into(),
                json!(expected_records(&self.shard, "")?.len()),
            );
        }
        Ok(metadata)
    }

    /// The report fields that name this selection, as `execution_metadata` produced them.
    pub fn metadata(&self) -> Outcome<Value> {
        self.ensure_valid()?;
        let mut result = self.coverage()?;
        let object = result
            .as_object_mut()
            .ok_or_else(|| crate::error::Failure::failed("shard coverage is not an object"))?;
        let (schema, interval, comparison, mut omitted) = match self.mode {
            Mode::Acceptance => return Ok(result),
            Mode::WorkerMemory => (
                "worker-memory-v1",
                "status_interval_seconds",
                "single confined worker diagnostic",
                vec!["idle audits", "incremental edits", "paired comparisons"],
            ),
            Mode::FirstSync => (
                "first-sync-v1",
                "activity_interval_seconds",
                "single diagnostic execution",
                vec![
                    "idle audits",
                    "incremental edits",
                    "reopen validation",
                    "paired comparisons",
                ],
            ),
        };
        let mut observer = json!({interval: 1, "controller_interval_seconds": 5, "publication_interval_seconds": 30,
            "comparison_scope": comparison});
        if self.revision == Revision::InstrumentedCandidate && self.mode == Mode::FirstSync {
            object.insert("instrumented".into(), json!(true));
            object.insert("batch_timing_schema".into(), json!("batch-attribution-v1"));
            observer["comparison_scope"] =
                json!("instrumented attribution only; elapsed time includes observer waits");
        }
        omitted.shrink_to_fit();
        for (key, value) in [
            ("execution_mode", json!(self.mode.as_str())),
            ("diagnostic_revision", json!(self.revision.as_str())),
            ("diagnostic_schema", json!(schema)),
            ("diagnostic_status", json!("failed")),
            ("scope", json!("diagnostic")),
            ("complete", json!(false)),
            ("repetitions", json!(1)),
            ("case_timeout_seconds", json!(3600)),
            ("observer", observer),
            ("expected_records", rows_value(&self.records()?)),
            ("omitted_phases", json!(omitted)),
        ] {
            object.insert(key.into(), value);
        }
        Ok(result)
    }
}

pub fn rows_value(rows: &[Row]) -> Value {
    Value::Array(
        rows.iter()
            .map(|(case, pair, revision)| json!([case, pair, revision]))
            .collect(),
    )
}

/// The case a mode runs: the worker diagnostic reshapes the SDK into one confined worker session.
pub fn execution_case(case: &Case, mode: Mode) -> Outcome<Case> {
    if mode != Mode::WorkerMemory {
        return Ok(case.clone());
    }
    if case.name != "generated-sdk" {
        return Err(Failure::failed("Worker memory requires the generated SDK"));
    }
    Ok(Case {
        mode: "worker",
        direction: "vm-to-host",
        pairs: 1,
        ..case.clone()
    })
}
