/// Host account and subordinate id files a jailer range must not overlap, in report order.
const FILES: [&str; 4] = ["/etc/passwd", "/etc/group", "/etc/subuid", "/etc/subgid"];

/// Refuses a jailer identity range that overlaps host accounts or subordinate id ranges.
pub fn ensure_reserved_range(base: u32, count: u32) -> anyhow::Result<()> {
    if let Some(first) = reserved_range_overlaps(base, count)?.first() {
        let name = first
            .split_once(':')
            .map_or(first.as_str(), |(name, _)| name);
        anyhow::bail!("jailer identity range overlaps {name}");
    }
    Ok(())
}

/// Every passwd, group, subuid and subgid entry inside `base..base + count`, as
/// `FILE: entry` lines. Missing subordinate files count as empty.
pub fn reserved_range_overlaps(base: u32, count: u32) -> anyhow::Result<Vec<String>> {
    let mut texts = Vec::new();
    for name in FILES {
        match std::fs::read_to_string(name) {
            Ok(text) => texts.push((name, text)),
            Err(e) if is_subordinate(name) && e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    overlaps(base, count, &texts)
}

/// Overlaps from file contents keyed by path; ids in account files are field 2.
pub(crate) fn overlaps(
    base: u32,
    count: u32,
    files: &[(&str, String)],
) -> anyhow::Result<Vec<String>> {
    let (first, end) = (u64::from(base), u64::from(base) + u64::from(count));
    let mut found = Vec::new();
    for (name, text) in files {
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let parts: Vec<_> = line.split(':').collect();
            if is_subordinate(name) {
                anyhow::ensure!(parts.len() == 3, "invalid subordinate identity file {name}");
                let start: u64 = parts[1].parse()?;
                let length: u64 = parts[2].parse()?;
                if first < start + length && start < end {
                    found.push(format!("{name}: {} {start}+{length}", parts[0]));
                }
            } else if let Some(id) = parts.get(2).and_then(|v| v.parse::<u32>().ok())
                && (first..end).contains(&u64::from(id))
            {
                found.push(format!("{name}: {} ({id})", parts[0]));
            }
        }
    }
    Ok(found)
}

fn is_subordinate(name: &str) -> bool {
    name.ends_with("/subuid") || name.ends_with("/subgid")
}
