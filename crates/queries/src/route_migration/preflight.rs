use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};
use serde_json::Value;

/// Inspect old JSON before applying schema migrations, so operators can back up first.
pub async fn ensure_outbound_migration_preflight(
    url: &str,
    legacy_config: bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !legacy_config,
        "legacy outbound configuration requires `migrate-outbound --dry-run`, then `migrate-outbound`, before startup"
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options).await?;
    for (table, kind) in [
        ("vms", "vm"),
        ("egress_policies", "policy"),
        ("mounts", "mount"),
        ("managed_server_trust", "trust"),
    ] {
        let exists = db
            .query_one(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
                [table.into()],
            ))
            .await?
            .is_some();
        if !exists {
            continue;
        }
        // These table names are constants above; resource content is never SQL text.
        let rows = db
            .query_all(Statement::from_string(
                DbBackend::Sqlite,
                format!("SELECT spec FROM {table} LIMIT 100001"),
            ))
            .await?;
        anyhow::ensure!(
            rows.len() <= 100_000,
            "outbound migration preflight exceeds resource limit"
        );
        for row in rows {
            let spec: String = row.try_get("", "spec")?;
            let value: Value = serde_json::from_str(&spec)?;
            anyhow::ensure!(
                !is_legacy(kind, &value),
                "stored {kind} has legacy outbound routes; run `migrate-outbound --dry-run`, then `migrate-outbound`, before startup"
            );
        }
    }
    db.close().await?;
    Ok(())
}
fn missing(value: &Value, field: &str) -> bool {
    value.get(field).is_none_or(Value::is_null)
}
fn asset(value: &Value) -> bool {
    matches!(value["kind"].as_str(), Some("remote" | "oci")) && missing(value, "connection")
}
fn policy(value: &Value) -> bool {
    value["http"]["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|rule| {
            rule["action"] != "deny" && (missing(rule, "connection") || !missing(rule, "upstream"))
        })
        || value["tunnels"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|tunnel| {
                missing(tunnel, "target_unix")
                    && (missing(tunnel, "connection") || !missing(tunnel, "upstream"))
            })
}
fn is_legacy(kind: &str, value: &Value) -> bool {
    match kind {
        "policy" => policy(value),
        "vm" => {
            policy(&value["egress"])
                || ["kernel", "rootfs", "initrd"]
                    .iter()
                    .any(|field| asset(&value[field]))
                || value["drives"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|drive| asset(&drive["asset"]))
        }
        "mount" => {
            value["source"]["kind"] == "s3"
                && (missing(&value["source"], "connection")
                    || !missing(&value["source"], "upstream_proxy"))
        }
        "trust" => {
            value["configuration"]["kind"] == "ssh"
                && (missing(&value["configuration"], "connection")
                    || !missing(&value["configuration"], "upstream_proxy_id"))
        }
        _ => unreachable!(),
    }
}
