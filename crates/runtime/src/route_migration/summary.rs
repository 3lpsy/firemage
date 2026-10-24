use super::RouteMigrationPlan;
use serde_json::Value;

impl RouteMigrationPlan {
    /// Include routing choices only; URLs, proxy auth and Secret values never enter the report.
    pub fn redacted_summary(&self) -> anyhow::Result<String> {
        let mut lines = vec![format!(
            "Outbound migration v{}: {} proxy definitions, {} stored definitions, {} snapshot policy views.",
            self.version,
            self.changes.proxies.len(),
            self.changes.rows.len(),
            self.changes.snapshots.len()
        )];
        for row in &self.changes.rows {
            let kind = match row.kind {
                firemage_queries::RouteMigrationKind::Vm => "vm",
                firemage_queries::RouteMigrationKind::Policy => "policy",
                firemage_queries::RouteMigrationKind::Mount => "mount",
                firemage_queries::RouteMigrationKind::Trust => "trust",
            };
            describe(
                self,
                &format!("{kind} {}", row.id),
                "",
                &serde_json::from_str(&row.before)?,
                &serde_json::from_str(&row.after)?,
                &mut lines,
            );
        }
        for snapshot in &self.changes.snapshots {
            let manifest: firemage_wire::SnapshotManifest =
                serde_json::from_str(&snapshot.manifest)?;
            describe(
                self,
                &format!("snapshot {}", snapshot.id),
                "egress",
                &serde_json::to_value(manifest.spec.egress)?,
                &serde_json::to_value(&snapshot.policy)?,
                &mut lines,
            );
        }
        if self.effective_before.oidc_outbound.is_none() {
            describe(
                self,
                "server",
                "oidc_outbound",
                &serde_json::json!({"upstream":{"mode": if self.effective_before.oidc_issuer.is_some() { "default" } else { "direct" }}}),
                &serde_json::to_value(&self.effective_after.oidc_outbound)?,
                &mut lines,
            );
        }
        Ok(lines.join("\n"))
    }
}
fn describe(
    plan: &RouteMigrationPlan,
    resource: &str,
    path: &str,
    before: &Value,
    after: &Value,
    lines: &mut Vec<String>,
) {
    match after {
        Value::Object(fields) => {
            if let Some(connection) = fields.get("connection")
                && connection.get("route").is_some()
                && before.get("connection") != Some(connection)
            {
                let old = match before.get("connection").filter(|value| !value.is_null()) {
                    Some(value) => selected(value),
                    None => legacy(plan, before),
                };
                let field = if path.is_empty() {
                    "connection".to_owned()
                } else {
                    format!("{path}.connection")
                };
                lines.push(format!(
                    "{resource} {field}: {old} -> {}; DNS {}",
                    selected(connection),
                    connection["dns"].as_str().unwrap_or(
                        if connection["route"]["mode"] == "direct" {
                            "server"
                        } else {
                            "proxy default"
                        }
                    )
                ));
            }
            for (name, value) in fields {
                if name == "connection" {
                    continue;
                }
                let next = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                describe(plan, resource, &next, &before[name], value, lines);
            }
        }
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                describe(
                    plan,
                    resource,
                    &format!("{path}[{index}]"),
                    &before[index],
                    value,
                    lines,
                );
            }
        }
        _ => {}
    }
}
fn selected(value: &Value) -> String {
    match value["route"]["mode"].as_str() {
        Some("proxy") => format!(
            "proxy {}",
            value["route"]["proxy"].as_str().unwrap_or("<invalid>")
        ),
        Some("direct") => "Direct".into(),
        _ => "<invalid route>".into(),
    }
}
fn legacy(plan: &RouteMigrationPlan, value: &Value) -> String {
    if let Some(id) = value["upstream_proxy"]
        .as_str()
        .or_else(|| value["upstream_proxy_id"].as_str())
    {
        return format!("legacy proxy {id}");
    }
    match value["upstream"]["mode"].as_str() {
        Some("direct") => "Direct".into(),
        Some("proxy") => format!(
            "legacy proxy {}",
            value["upstream"]["proxy"].as_str().unwrap_or("<invalid>")
        ),
        Some("inline") => "inline proxy".into(),
        _ if plan.effective_before.egress_upstream.is_some() => "global proxy".into(),
        _ => "Direct (legacy default)".into(),
    }
}
