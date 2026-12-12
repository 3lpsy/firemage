use toml::{Table, Value};

/// Merges `over` into `base`: tables merge key by key, any other value replaces.
pub(crate) fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Concatenates every array leaf of `append` onto the same path of `target`, creating
/// absent arrays; `path` names the position in errors (`append.mounts`).
pub(crate) fn append(target: &mut Table, append: &Table, path: &str) -> anyhow::Result<()> {
    for (key, value) in append {
        let at = format!("{path}.{key}");
        match value {
            Value::Table(inner) => {
                let slot = target
                    .entry(key.clone())
                    .or_insert_with(|| Value::Table(Table::new()));
                let Value::Table(slot) = slot else {
                    return Err(firemage_errors::invalid!(
                        "{at} is a table but the merged value is not"
                    ));
                };
                self::append(slot, inner, &at)?;
            }
            Value::Array(items) => {
                let slot = target
                    .entry(key.clone())
                    .or_insert_with(|| Value::Array(Vec::new()));
                let Value::Array(slot) = slot else {
                    return Err(firemage_errors::invalid!(
                        "{at} is an array but the merged value is not"
                    ));
                };
                slot.extend(items.iter().cloned());
            }
            _ => return Err(firemage_errors::invalid!("{at} is not an array")),
        }
    }
    Ok(())
}
