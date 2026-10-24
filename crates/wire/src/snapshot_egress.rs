use serde::{Deserialize, Deserializer, de::Error};
use serde_json::{Value, json};

/// Decode historical snapshot metadata without changing the original archive bytes.
pub(crate) fn spec<'de, D: Deserializer<'de>>(deserializer: D) -> Result<crate::VmSpec, D::Error> {
    let mut value = Value::deserialize(deserializer)?;
    if let Some(policy) = value.get_mut("egress").and_then(Value::as_object_mut)
        && (policy.contains_key("inherit_upstream") || policy.contains_key("upstream"))
    {
        let inherit = match policy.remove("inherit_upstream") {
            None => true,
            Some(Value::Bool(value)) => value,
            _ => {
                return Err(D::Error::custom(
                    "invalid legacy snapshot upstream inheritance",
                ));
            }
        };
        let route = match policy.remove("upstream").filter(|v| !v.is_null()) {
            Some(proxy) => {
                let proxy: firemage_egress_policy::UpstreamProxy =
                    serde_json::from_value(proxy).map_err(D::Error::custom)?;
                proxy.validate().map_err(D::Error::custom)?;
                json!({"mode":"inline", "proxy":proxy})
            }
            None => json!({"mode":if inherit {"default"} else {"direct"}}),
        };
        if let Some(rules) = policy
            .get_mut("http")
            .and_then(|http| http.get_mut("rules"))
            .and_then(Value::as_array_mut)
        {
            for rule in rules {
                let rule = rule
                    .as_object_mut()
                    .ok_or_else(|| D::Error::custom("invalid snapshot HTTP rule"))?;
                if rule.contains_key("upstream") {
                    return Err(D::Error::custom(
                        "mixed legacy and per-rule snapshot upstreams",
                    ));
                }
                if rule.get("action").and_then(Value::as_str) != Some("deny") {
                    rule.insert("upstream".into(), route.clone());
                }
            }
        }
        if let Some(tunnels) = policy.get_mut("tunnels").and_then(Value::as_array_mut) {
            for tunnel in tunnels {
                let tunnel = tunnel
                    .as_object_mut()
                    .ok_or_else(|| D::Error::custom("invalid snapshot tunnel"))?;
                if tunnel.contains_key("upstream") {
                    return Err(D::Error::custom(
                        "mixed legacy and per-rule snapshot upstreams",
                    ));
                }
                tunnel.insert("upstream".into(), route.clone());
            }
        }
    }
    serde_json::from_value(value).map_err(D::Error::custom)
}
