use std::ops::Range;

/// Lines of `draft` (0-based ranges) that differ from `base`. Common leading and trailing lines
/// are skipped; an equal-length middle is compared line by line, otherwise it is one change.
/// A pure deletion marks the line that follows it.
pub(crate) fn changed_lines(base: &str, draft: &str) -> Vec<Range<usize>> {
    if base == draft {
        return Vec::new();
    }
    let old: Vec<&str> = base.split('\n').collect();
    let new: Vec<&str> = draft.split('\n').collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    );
    if new.is_empty() {
        let line = if suffix == 0 {
            prefix.saturating_sub(1)
        } else {
            prefix
        };
        return std::iter::once(line..line + 1).collect();
    }
    if old.len() != new.len() {
        return std::iter::once(prefix..prefix + new.len()).collect();
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (index, _) in old.iter().zip(new).enumerate().filter(|(_, (a, b))| a != b) {
        let line = prefix + index;
        match ranges.last_mut() {
            Some(range) if range.end == line => range.end += 1,
            _ => ranges.push(line..line + 1),
        }
    }
    ranges
}

#[cfg(test)]
#[path = "tests/changes_tests.rs"]
mod tests;
