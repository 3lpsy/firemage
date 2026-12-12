use serde_json::{Map, Value, json};

/// Drops repeated status snapshots and echoed configuration; they are observations, not work.
pub fn compact(mut result: Value) -> Value {
    if let Some(object) = result.as_object_mut() {
        for key in ["final_status", "config", "hello"] {
            object.remove(key);
        }
    }
    result
}

/// Completed phase timings only: fixed keys and u64 scalars keep this under 2 KiB.
pub fn completed_diagnostics(result: &Value) -> Value {
    let mut detail = Map::new();
    for name in [
        "generation_ns",
        "initial_sync_wall_ns",
        "first_correct_visibility_ns",
    ] {
        if let Some(value) = result.get(name).filter(|value| value.is_u64()) {
            detail.insert(name.into(), value.clone());
        }
    }
    for name in [
        "initial_convergence",
        "final_convergence",
        "conflict_convergence",
        "recovery_convergence",
        "post_reopen_validation",
    ] {
        let last = if name == "post_reopen_validation" {
            "reopen_wall_ns"
        } else {
            "total_wall_ns"
        };
        let fields = ["sync_wall_ns", "oracle_wall_ns", last];
        let Some(phase) = result.get(name).and_then(Value::as_object) else {
            continue;
        };
        if fields
            .iter()
            .all(|field| phase.get(*field).is_some_and(Value::is_u64))
        {
            detail.insert(
                name.into(),
                Value::Object(
                    fields
                        .iter()
                        .map(|field| (field.to_string(), phase[*field].clone()))
                        .collect(),
                ),
            );
        }
    }
    if detail.is_empty() {
        return json!({});
    }
    detail.insert("schema".into(), json!("completed-phases-v1"));
    detail.insert("scope".into(), json!("diagnostic only"));
    Value::Object(detail)
}

/// The one-line console summary a finished record prints.
pub fn completion_line(record: &Value) -> String {
    let label = if record.get("scope") == Some(&json!("diagnostic")) {
        "diagnostic iteration"
    } else {
        "pair"
    };
    let seconds = record["case_elapsed_ns"].as_u64().unwrap_or_default() as f64 / 1e9;
    let mut line = format!(
        "Benchmark completed {}: {}, {label} {}: {} in {seconds:.1}s including cleanup",
        record["case"].as_str().unwrap_or_default(),
        record["revision"].as_str().unwrap_or_default(),
        record["pair"].as_u64().unwrap_or_default() + 1,
        record["status"].as_str().unwrap_or_default(),
    );
    let error = record
        .get("cleanup_error")
        .or_else(|| record.get("error"))
        .and_then(Value::as_str);
    if let Some(error) = error.filter(|error| !error.is_empty()) {
        let short: String = error.chars().take(160).collect();
        line += &format!(" error={}", json!(short));
    }
    line
}

/// Truncates an error message to the bounded size reports retain.
pub fn bounded(message: &str, maximum: usize) -> String {
    message.chars().take(maximum).collect()
}

/// Attaches a failed case's completed timings, attribution and worker evidence, as `retain_diagnostics` did.
pub fn retain(
    result: &Map<String, Value>,
    mut error: crate::error::Failure,
) -> crate::error::Failure {
    let detail = completed_diagnostics(&Value::Object(result.clone()));
    if detail.as_object().is_some_and(|detail| !detail.is_empty()) {
        error.evidence.diagnostics = Some(detail);
    }
    if let Some(attribution) = result.get("batch_attribution") {
        error.evidence.attribution = Some(attribution.clone());
    }
    if let Some(memory) = result.get("worker_memory") {
        error.evidence.worker_memory = Some(memory.clone());
        if error.evidence.samples.is_none() {
            error.evidence.samples = Some(
                result
                    .get("samples")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
    }
    error
}
