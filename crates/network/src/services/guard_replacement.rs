/// Call only after proving ownership of both guard tables; the entire script stays atomic.
pub(crate) fn replacement_guard_rules(id: &str, rules: &str) -> anyhow::Result<String> {
    let (_, table) = crate::identifiers(id)?;
    let mut rules = rules.to_owned();
    // Flushing a table clears rules but retains named sets and their revoked lease elements.
    for suffix in ["services", "icmp"] {
        let name = format!("{table}{suffix}");
        let prefix = format!("add table inet {name}\nflush table inet {name}\n");
        anyhow::ensure!(
            rules.matches(&prefix).count() == 1,
            "invalid generated guard replacement for {name}"
        );
        rules = rules.replacen(
            &prefix,
            &format!("add table inet {name}\ndelete table inet {name}\nadd table inet {name}\n"),
            1,
        );
    }
    Ok(rules)
}
