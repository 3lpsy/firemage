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
            .query_one_raw(Statement::from_sql_and_values(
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
            .query_all_raw(Statement::from_string(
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
fn is_missing(value: &Value, field: &str) -> bool {
    value.get(field).is_none_or(Value::is_null)
}
fn asset(value: &Value) -> bool {
    matches!(value["kind"].as_str(), Some("remote" | "oci")) && is_missing(value, "connection")
}
fn policy(value: &Value) -> bool {
    value["http"]["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|rule| {
            rule["action"] != "deny"
                && (is_missing(rule, "connection") || !is_missing(rule, "upstream"))
        })
        || value["tunnels"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|tunnel| {
                is_missing(tunnel, "target_unix")
                    && (is_missing(tunnel, "connection") || !is_missing(tunnel, "upstream"))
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
                && (is_missing(&value["source"], "connection")
                    || !is_missing(&value["source"], "upstream_proxy"))
        }
        "trust" => {
            value["configuration"]["kind"] == "ssh"
                && (is_missing(&value["configuration"], "connection")
                    || !is_missing(&value["configuration"], "upstream_proxy_id"))
        }
        _ => unreachable!(),
    }
}
