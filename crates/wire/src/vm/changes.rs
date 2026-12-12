use crate::VmSpec;
use serde_json::Value;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VmChangedField {
    pub field: String,
    pub requires_restart: bool,
}

/// Classifies the complete normalized document, including fields an older editor omits.
pub fn vm_changed_fields(
    previous: &VmSpec,
    candidate: &VmSpec,
) -> anyhow::Result<Vec<VmChangedField>> {
    let mut previous = previous.clone();
    let mut candidate = candidate.clone();
    previous.normalize_kind();
    candidate.normalize_kind();
    // Runtime authorizes supplied IDs before filling legacy bindings. Assigning their first
    // identity changes no guest input; existing identities and all other fields still compare.
    for (before, after) in previous.attachments.iter().zip(&mut candidate.attachments) {
        if before.attachment_id.is_none() {
            after.attachment_id = None;
        }
    }
    let proxy_port_changed = previous.guest_proxy_port() != candidate.guest_proxy_port();
    let needs_control_boot = !previous.is_provisioned() && candidate.is_provisioned();
    let startup_only = previous.mounts.len() == candidate.mounts.len()
        && previous
            .mounts
            .iter()
            .zip(&candidate.mounts)
            .all(|(before, after)| before.is_data_binding_equal(after));
    let rootfs_auth_edit = previous.is_rootfs_auth_edit(&candidate);
    let before = spec_fields(previous)?;
    let after = spec_fields(candidate)?;
    let mut fields = Vec::new();
    let names: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
    for name in names {
        if before.get(name) == after.get(name)
            || (name == "egress_http_port" && !proxy_port_changed)
        {
            continue;
        }
        if name == "rootfs" && rootfs_auth_edit {
            fields.push(VmChangedField {
                field: "rootfs.registry.auth".into(),
                requires_restart: false,
            });
        } else if name == "mounts" && startup_only {
            fields.push(VmChangedField {
                field: "mounts.startup".into(),
                requires_restart: false,
            });
        } else if name == "security" {
            let security = before.get(name).and_then(Value::as_object).ok_or_else(|| {
                firemage_errors::invalid!("VM security settings must serialize to an object")
            })?;
            for key in security.keys() {
                if security.get(key).unwrap_or(&Value::Null)
                    != after
                        .get(name)
                        .and_then(|fields| fields.get(key))
                        .unwrap_or(&Value::Null)
                {
                    fields.push(VmChangedField {
                        field: format!("security.{key}"),
                        requires_restart: key != "cpu_percent",
                    });
                }
            }
        } else if name == "web_terminal" && before.get(name).is_some() && after.get(name).is_some()
        {
            let keys: std::collections::BTreeSet<_> = before[name]
                .as_object()
                .into_iter()
                .flat_map(|v| v.keys())
                .chain(after[name].as_object().into_iter().flat_map(|v| v.keys()))
                .collect();
            for key in keys {
                if before[name].get(key).unwrap_or(&Value::Null)
                    != after[name].get(key).unwrap_or(&Value::Null)
                {
                    // The server resolves these on every connection; the helper keeps the rest.
                    fields.push(VmChangedField {
                        field: format!("web_terminal.{key}"),
                        requires_restart: !matches!(key.as_str(), "command" | "user" | "sessions"),
                    });
                }
            }
        } else {
            fields.push(VmChangedField {
                field: name.clone(),
                requires_restart: (needs_control_boot
                    && matches!(name.as_str(), "mounts" | "web_terminal"))
                    || !matches!(
                        name.as_str(),
                        "name"
                            | "description"
                            | "keep_latest"
                            | "monitoring"
                            | "mounts"
                            | "services"
                            | "egress"
                            | "egress_policies"
                            | "socks_listener"
                            | "web_terminal"
                    ),
            });
        }
    }
    if proxy_port_changed && !fields.iter().any(|field| field.field == "egress_http_port") {
        fields.push(VmChangedField {
            field: "egress_http_port".into(),
            requires_restart: true,
        });
    }
    Ok(fields)
}

fn spec_fields(spec: VmSpec) -> anyhow::Result<serde_json::Map<String, Value>> {
    match serde_json::to_value(spec)? {
        Value::Object(fields) => Ok(fields),
        _ => Err(firemage_errors::invalid!(
            "VM specification must serialize to an object"
        )),
    }
}
