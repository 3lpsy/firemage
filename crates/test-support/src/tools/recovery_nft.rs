use anyhow::{Context, bail};
use regex::Regex;
use serde_json::{Value, json};

/// Applies the table additions, comments and deletions of an `nft -f -` script; rules are ignored.
pub fn apply(state: &mut Value, script: &str) -> anyhow::Result<()> {
    let pattern =
        Regex::new(r#"(?m)^(?:(add|delete) )?table (\w+) (\w+)(?:\s*\{\s*comment "([^"]*)";)?"#)?;
    let tables = state["tables"].as_array_mut().context("tables")?;
    for capture in pattern.captures_iter(script) {
        let (family, name) = (&capture[2], &capture[3]);
        let existing = tables
            .iter()
            .position(|table| table["family"] == family && table["name"] == name);
        if capture
            .get(1)
            .is_some_and(|action| action.as_str() == "delete")
        {
            if let Some(index) = existing {
                tables.remove(index);
            }
            continue;
        }
        let index = existing.unwrap_or_else(|| {
            tables.push(json!({"family": family, "name": name}));
            tables.len() - 1
        });
        if let Some(comment) = capture.get(4).filter(|comment| !comment.is_empty()) {
            tables[index]["comment"] = json!(comment.as_str());
        }
    }
    Ok(())
}

/// Answers `nft -j list ruleset` and `nft list table`: pending gates render their ingress drop
/// chain, the link's own table its legacy rules and any other table nothing.
pub fn inspect(state: &Value, args: &[&str]) -> anyhow::Result<()> {
    let tables = state["tables"].as_array().context("tables")?;
    if args == ["-j", "list", "ruleset"] {
        let tables: Vec<Value> = tables.iter().map(|table| json!({"table": table})).collect();
        println!("{}", json!({"nftables": tables}));
        return Ok(());
    }
    if !args.contains(&"table") {
        bail!("unexpected nft call {args:?}");
    }
    let name = *args.last().context("table name")?;
    let device = state["link"]["ifname"].as_str().context("no link");
    if name.ends_with("pending") {
        let table = tables
            .iter()
            .find(|table| table["name"] == name)
            .context("no such table")?;
        let comment = match table.get("comment") {
            Some(comment) => format!("comment \"{}\";", comment.as_str().context("comment")?),
            None => String::new(),
        };
        println!(
            "table netdev {name} {{ {comment} chain ingress {{ type filter hook ingress device \"{}\" priority -501; policy drop; }} }}",
            device?
        );
    } else if name == device? {
        println!(
            "{}",
            state["legacy_rules"].as_str().context("legacy rules")?
        );
    } else {
        println!();
    }
    Ok(())
}
