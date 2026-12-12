use crate::form::ServiceForm;
use serde_json::Value;

/// A stored map's alias and route names, which an edit may keep under the older rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredNames {
    pub alias: Option<String>,
    pub routes: Vec<String>,
}

impl StoredNames {
    /// From a catalog row; a new map has none.
    pub fn new(row: &Value) -> Self {
        let definition = &row["definition"];
        let routes = definition["routes"].as_array().into_iter().flatten();
        Self {
            alias: definition["alias"].as_str().map(str::to_owned),
            routes: routes
                .filter_map(|route| route["name"].as_str().map(str::to_owned))
                .collect(),
        }
    }

    /// The stored route name equal to `name`, which passes the alias rule as kept.
    pub fn route(&self, name: &str) -> Option<String> {
        self.routes.iter().find(|stored| *stored == name).cloned()
    }

    /// The map name and every route name under the alias rule; stored names pass.
    pub fn ensure(&self, form: &ServiceForm) -> Result<(), String> {
        let previous = self.alias.as_deref();
        firemage_wire::ensure_alias_change("service map name", &form.alias, previous)
            .map_err(|e| e.to_string())?;
        for route in &form.routes {
            let previous = self.route(&route.name);
            firemage_wire::ensure_alias_change(
                "service route name",
                &route.name,
                previous.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
