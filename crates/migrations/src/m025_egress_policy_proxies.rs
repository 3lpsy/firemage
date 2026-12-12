use sea_orm_migration::{
    prelude::*,
    sea_orm::{ConnectionTrait, Statement, TransactionTrait},
};
use serde_json::{Value, json};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        let backend = tx.get_database_backend();
        let rows = tx
            .query_all_raw(Statement::from_string(
                backend,
                "SELECT id, owner_id, spec, upstream_proxy_id FROM egress_policies",
            ))
            .await?;
        for row in rows {
            let id: String = row.try_get("", "id")?;
            let owner: String = row.try_get("", "owner_id")?;
            let proxy: Option<String> = row.try_get("", "upstream_proxy_id")?;
            if let Some(proxy) = &proxy {
                let valid = tx
                    .query_one_raw(Statement::from_sql_and_values(
                        backend,
                        "SELECT id FROM upstream_proxies WHERE id = ? AND owner_id = ?",
                        [proxy.clone().into(), owner.into()],
                    ))
                    .await?;
                if valid.is_none() {
                    return Err(DbErr::Custom("invalid policy upstream owner".into()));
                }
            }
            let mut policy: Value =
                serde_json::from_str(&row.try_get::<String>("", "spec")?).map_err(invalid)?;
            convert(&mut policy, proxy.as_deref())?;
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                "UPDATE egress_policies SET spec = ? WHERE id = ?",
                [policy.to_string().into(), id.into()],
            ))
            .await?;
        }
        let vms = tx
            .query_all_raw(Statement::from_string(backend, "SELECT id, spec FROM vms"))
            .await?;
        for row in vms {
            let mut spec: Value =
                serde_json::from_str(&row.try_get::<String>("", "spec")?).map_err(invalid)?;
            if let Some(policy) = spec.get_mut("egress").filter(|v| !Value::is_null(v)) {
                convert(policy, None)?;
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    "UPDATE vms SET spec = ? WHERE id = ?",
                    [
                        spec.to_string().into(),
                        row.try_get::<String>("", "id")?.into(),
                    ],
                ))
                .await?;
            }
        }
        // Preserve restrictive child references while replacing the obsolete parent column.
        for sql in [
            "CREATE TABLE egress_bindings_backup AS SELECT * FROM vm_egress_policies",
            "DROP TABLE vm_egress_policies",
            "CREATE TABLE egress_policies_new (id TEXT PRIMARY KEY NOT NULL, owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE RESTRICT, alias TEXT NOT NULL, revision BIGINT NOT NULL, spec TEXT NOT NULL)",
            "INSERT INTO egress_policies_new SELECT id, owner_id, alias, revision, spec FROM egress_policies",
            "DROP TABLE egress_policies",
            "ALTER TABLE egress_policies_new RENAME TO egress_policies",
            "CREATE UNIQUE INDEX egress_policies_owner_alias ON egress_policies(owner_id, alias)",
            "CREATE UNIQUE INDEX egress_policies_id_owner ON egress_policies(id, owner_id)",
            "CREATE TABLE vm_egress_policies (vm_id TEXT PRIMARY KEY NOT NULL, owner_id TEXT NOT NULL, policy_id TEXT NOT NULL, FOREIGN KEY(vm_id, owner_id) REFERENCES vms(id, owner_id) ON DELETE CASCADE, FOREIGN KEY(policy_id, owner_id) REFERENCES egress_policies(id, owner_id) ON DELETE RESTRICT)",
            "CREATE INDEX vm_egress_policies_policy ON vm_egress_policies(policy_id)",
            "INSERT INTO vm_egress_policies SELECT * FROM egress_bindings_backup",
            "DROP TABLE egress_bindings_backup",
            "CREATE TABLE egress_policy_proxies (policy_id TEXT NOT NULL, owner_id TEXT NOT NULL, proxy_id TEXT NOT NULL, PRIMARY KEY(policy_id, proxy_id), FOREIGN KEY(policy_id, owner_id) REFERENCES egress_policies(id, owner_id) ON DELETE CASCADE, FOREIGN KEY(proxy_id, owner_id) REFERENCES upstream_proxies(id, owner_id) ON DELETE RESTRICT)",
            "CREATE INDEX egress_policy_proxies_proxy ON egress_policy_proxies(proxy_id, owner_id)",
        ] {
            tx.execute_raw(Statement::from_string(backend, sql)).await?;
        }
        let rows = tx
            .query_all_raw(Statement::from_string(
                backend,
                "SELECT id, owner_id, spec FROM egress_policies",
            ))
            .await?;
        for row in rows {
            let policy: Value =
                serde_json::from_str(&row.try_get::<String>("", "spec")?).map_err(invalid)?;
            let rules = policy["http"]["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(policy["tunnels"].as_array().into_iter().flatten());
            let refs: std::collections::BTreeSet<_> = rules
                .filter_map(|rule| rule["upstream"]["proxy"].as_str())
                .collect();
            for proxy in refs {
                tx.execute_raw(Statement::from_sql_and_values(backend,
                    "INSERT INTO egress_policy_proxies(policy_id, owner_id, proxy_id) VALUES (?, ?, ?)",
                    [row.try_get::<String>("", "id")?.into(), row.try_get::<String>("", "owner_id")?.into(), proxy.into()])).await?;
            }
        }
        if !tx
            .query_all_raw(Statement::from_string(backend, "PRAGMA foreign_key_check"))
            .await?
            .is_empty()
        {
            return Err(DbErr::Custom(
                "egress migration foreign key validation failed".into(),
            ));
        }
        tx.commit().await
    }

    async fn down(&self, _: &SchemaManager) -> Result<(), DbErr> {
        Err(DbErr::Custom(
            "per-rule upstream routes cannot be downgraded without losing routing choices".into(),
        ))
    }
}

fn invalid(error: impl std::fmt::Display) -> DbErr {
    DbErr::Custom(format!("invalid legacy egress policy: {error}"))
}

fn convert(policy: &mut Value, proxy_id: Option<&str>) -> Result<(), DbErr> {
    let policy = policy
        .as_object_mut()
        .ok_or_else(|| invalid("expected an object"))?;
    let inline = policy.remove("upstream").filter(|v| !Value::is_null(v));
    if let Some(proxy) = &inline {
        let fields = proxy
            .as_object()
            .ok_or_else(|| invalid("upstream must be an object"))?;
        if fields
            .keys()
            .any(|key| !["url", "username", "password", "ca_pem"].contains(&key.as_str()))
            || fields.get("url").and_then(Value::as_str).is_none()
        {
            return Err(invalid("invalid upstream fields"));
        }
    }
    let inherit = match policy.remove("inherit_upstream") {
        None => true,
        Some(Value::Bool(value)) => value,
        _ => return Err(invalid("inherit_upstream must be boolean")),
    };
    let route = if let Some(proxy) = proxy_id {
        json!({"mode":"proxy", "proxy":proxy})
    } else if let Some(proxy) = inline {
        json!({"mode":"inline", "proxy":proxy})
    } else {
        json!({"mode":if inherit { "default" } else { "direct" }})
    };
    if let Some(http) = policy.get_mut("http").filter(|v| !Value::is_null(v)) {
        let http = http
            .as_object_mut()
            .ok_or_else(|| invalid("http must be an object"))?;
        if let Some(rules) = http.get_mut("rules") {
            for rule in rules
                .as_array_mut()
                .ok_or_else(|| invalid("rules must be an array"))?
            {
                let rule = rule
                    .as_object_mut()
                    .ok_or_else(|| invalid("rule must be an object"))?;
                if rule
                    .get("host")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                    || rule
                        .get("action")
                        .is_some_and(|value| !matches!(value.as_str(), Some("allow" | "deny")))
                    || rule.get("scheme").is_some_and(|value| {
                        !matches!(value.as_str(), Some("any" | "http" | "https"))
                    })
                {
                    return Err(invalid("invalid HTTP rule fields"));
                }
                if rule.contains_key("upstream") {
                    return Err(invalid("mixed legacy and per-rule routes"));
                }
                if rule.get("action").and_then(Value::as_str) != Some("deny") {
                    rule.insert("upstream".into(), route.clone());
                }
            }
        }
    }
    if let Some(tunnels) = policy.get_mut("tunnels") {
        for tunnel in tunnels
            .as_array_mut()
            .ok_or_else(|| invalid("tunnels must be an array"))?
        {
            let tunnel = tunnel
                .as_object_mut()
                .ok_or_else(|| invalid("tunnel must be an object"))?;
            if tunnel.contains_key("upstream") {
                return Err(invalid("mixed legacy and per-rule routes"));
            }
            tunnel.insert("upstream".into(), route.clone());
        }
    }
    Ok(())
}
