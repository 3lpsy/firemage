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
    let before = serde_json::to_value(previous)?;
    let after = serde_json::to_value(candidate)?;
    let mut fields = Vec::new();
    let names: std::collections::BTreeSet<_> = before
        .as_object()
        .unwrap()
        .keys()
        .chain(after.as_object().unwrap().keys())
        .collect();
    for name in names {
        if before.get(name) == after.get(name)
            || (name == "egress_http_port" && !proxy_port_changed)
        {
            continue;
        }
        if name == "mounts" && startup_only {
            fields.push(VmChangedField {
                field: "mounts.startup".into(),
                requires_restart: false,
            });
        } else if name == "security" {
            for key in before[name].as_object().unwrap().keys() {
                if before[name][key] != after[name][key] {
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
