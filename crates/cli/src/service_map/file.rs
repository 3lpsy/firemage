use firemage_wire::ServiceMapDefinition;
use std::path::Path;

/// Omitted route IDs retain the existing named route on update, or receive a new ID.
pub fn read(
    path: &Path,
    previous: Option<&ServiceMapDefinition>,
) -> anyhow::Result<ServiceMapDefinition> {
    let mut value: toml::Value = firemage_redact::from_toml(&std::fs::read_to_string(path)?)?;
    if let Some(routes) = value.get_mut("routes").and_then(toml::Value::as_array_mut) {
        for route in routes {
            let route = route
                .as_table_mut()
                .ok_or_else(|| anyhow::anyhow!("service route must be a table"))?;
            if !route.contains_key("id") {
                let name = route.get("name").and_then(toml::Value::as_str);
                let id = previous
                    .and_then(|map| map.routes.iter().find(|r| Some(r.name.as_str()) == name))
                    .map(|route| route.id.clone())
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                route.insert("id".into(), toml::Value::String(id));
            }
        }
    }
    let mut definition: ServiceMapDefinition = value
        .try_into()
        .map_err(|error| firemage_redact::toml_error(&error, ""))?;
    definition.normalize().map_err(anyhow::Error::msg)?;
    definition.ensure_valid().map_err(anyhow::Error::msg)?;
    Ok(definition)
}
