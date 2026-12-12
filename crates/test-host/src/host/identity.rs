//! A host UID/GID range no account, group or subordinate range uses, for jailed VMs and workers.

use anyhow::bail;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdRange {
    pub base: u32,
    pub count: u32,
}

impl IdRange {
    pub fn unused(count: u32) -> anyhow::Result<Self> {
        let mut occupied = Vec::new();
        for (file, has_length) in [
            ("/etc/passwd", false),
            ("/etc/group", false),
            ("/etc/subuid", true),
            ("/etc/subgid", true),
        ] {
            if Path::new(file).exists() {
                occupied.extend(occupied_ranges(&std::fs::read_to_string(file)?, has_length));
            }
        }
        Self::first_free(&occupied, count)
    }

    pub fn first_free(occupied: &[(u64, u64)], count: u32) -> anyhow::Result<Self> {
        let width = u64::from(count);
        let mut base = 1_000_000u64;
        while base + width <= 2_000_000_000 {
            if occupied
                .iter()
                .all(|&(start, end)| base + width <= start || base >= end)
            {
                return Ok(Self {
                    base: base as u32,
                    count,
                });
            }
            base += width;
        }
        bail!("no unused identity range of {count}")
    }

    /// Disjoint sub-range `index` of size `width` inside this reserved range.
    pub fn slice(&self, index: u32, width: u32) -> anyhow::Result<Self> {
        let start = index
            .checked_mul(width)
            .filter(|&start| {
                start
                    .checked_add(width)
                    .is_some_and(|end| end <= self.count)
            })
            .ok_or_else(|| anyhow::anyhow!("identity slot {index} exceeds reserved range"))?;
        Ok(Self {
            base: self.base + start,
            count: width,
        })
    }
}

/// `[start, end)` ranges from passwd/group (`name:x:id:...`) or subid (`name:start:length`) lines.
pub fn occupied_ranges(text: &str, has_length: bool) -> Vec<(u64, u64)> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            if has_length {
                let start = fields.get(1)?.parse::<u64>().ok()?;
                Some((start, start + fields.get(2)?.parse::<u64>().ok()?))
            } else {
                let id = fields.get(2)?.parse::<u64>().ok()?;
                Some((id, id + 1))
            }
        })
        .collect()
}
