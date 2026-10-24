use firemage_wire::alias_from;
use std::collections::HashSet;

/// A free alias for a file dropped into a catalog directory: the basename made rule-abiding
/// (`vmlinux-6.1` becomes `vmlinux-6-1`), then `-1`..`-2048`, then a timestamp.
pub(crate) fn available_alias(filename: &str, used: &HashSet<String>) -> String {
    available_alias_at(filename, used, chrono::Utc::now())
}

fn available_alias_at(
    filename: &str,
    used: &HashSet<String>,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    let basename = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    // A basename with no letter or digit; an ID-shaped one still takes a numbered suffix.
    let base = if alias_from(basename, "-1").is_some() {
        basename
    } else {
        "file"
    };
    let suffixes = std::iter::once(String::new()).chain((1..=2048).map(|n| format!("-{n}")));
    for suffix in suffixes {
        if let Some(candidate) = alias_from(base, &suffix).filter(|alias| !used.contains(alias)) {
            return candidate;
        }
    }
    let mut timestamp = now;
    loop {
        let candidate = timestamp.format("%Y%m%dT%H%M%S%9fZ").to_string();
        if !used.contains(&candidate) {
            return candidate;
        }
        timestamp += chrono::Duration::nanoseconds(1);
    }
}

#[cfg(test)]
#[path = "tests/catalog_alias_tests.rs"]
mod tests;
