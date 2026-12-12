use firemage_mount_types::RelativePath;
use std::io;

struct Pattern {
    bytes: Vec<u8>,
    is_exception: bool,
    literal_len: usize,
}

#[derive(Default)]
pub struct IgnoreRules {
    patterns: Vec<Pattern>,
    include: bool,
    ordered: bool,
}

impl IgnoreRules {
    pub fn new(patterns: &[String]) -> io::Result<Self> {
        firemage_mount_types::ensure_ignore_patterns(patterns).map_err(io::Error::other)?;
        Ok(Self::compile(patterns, false))
    }

    pub(crate) fn for_includes(patterns: &[String]) -> io::Result<Self> {
        firemage_mount_types::ensure_include_patterns(patterns).map_err(io::Error::other)?;
        Ok(Self::compile(patterns, true))
    }

    pub(crate) fn compile(patterns: &[String], include: bool) -> Self {
        Self {
            include,
            ordered: !include
                && patterns
                    .iter()
                    .any(|p| p.starts_with('!') || p.starts_with("\\!")),
            patterns: patterns
                .iter()
                .map(|raw| {
                    let (pattern, is_exception) = if include {
                        (raw.as_str(), false)
                    } else if let Some(pattern) = raw.strip_prefix('!') {
                        (pattern, true)
                    } else {
                        (
                            raw.strip_prefix("\\!").map_or(raw.as_str(), |_| &raw[1..]),
                            false,
                        )
                    };
                    let bytes = pattern.trim_end_matches('/').as_bytes().to_vec();
                    let literal_len = bytes
                        .iter()
                        .position(|b| *b == b'*' || *b == b'?')
                        .unwrap_or(bytes.len());
                    Pattern {
                        bytes,
                        is_exception,
                        literal_len,
                    }
                })
                .collect(),
        }
    }

    pub fn is_ignored(&self, path: &RelativePath) -> bool {
        self.is_ignored_bytes(path.as_bytes())
    }

    pub(crate) fn is_ordered_ignore_required(&self) -> bool {
        self.ordered
    }

    pub fn is_ignored_bytes(&self, bytes: &[u8]) -> bool {
        if is_private(bytes) {
            return true;
        }
        self.patterns
            .iter()
            .rev()
            .find(|pattern| self.is_match(pattern, bytes))
            .is_some_and(|pattern| !pattern.is_exception)
    }

    /// Only exceptions after the winning exclusion can reopen an ancestor.
    pub(crate) fn is_exception_parent(&self, bytes: &[u8]) -> bool {
        if is_private(bytes) {
            return false;
        }
        for pattern in self.patterns.iter().rev() {
            if pattern.is_exception && pattern.is_descendant_possible(bytes) {
                return true;
            }
            if !pattern.is_exception && self.is_match(pattern, bytes) {
                return false;
            }
        }
        false
    }

    fn is_match(&self, pattern: &Pattern, bytes: &[u8]) -> bool {
        let matches = if self.include {
            crate::include_match::is_match
        } else {
            super::is_match
        };
        if !pattern.bytes.contains(&b'/') {
            bytes
                .split(|b| *b == b'/')
                .any(|part| matches(&pattern.bytes, part))
        } else {
            matches(&pattern.bytes, bytes)
                || bytes
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| **b == b'/')
                    .any(|(index, _)| matches(&pattern.bytes, &bytes[..index]))
        }
    }
}

impl Pattern {
    fn is_descendant_possible(&self, path: &[u8]) -> bool {
        if !self.bytes.contains(&b'/') {
            return true;
        }
        let literal = &self.bytes[..self.literal_len];
        if self.literal_len == self.bytes.len() {
            return literal.starts_with(path) && literal.get(path.len()) == Some(&b'/');
        }
        literal.starts_with(path) && matches!(literal.get(path.len()), None | Some(b'/'))
            || path.starts_with(literal)
    }
}

fn is_private(bytes: &[u8]) -> bool {
    bytes
        .split(|b| *b == b'/')
        .any(|part| part.starts_with(b".firemage-stage-") || part.starts_with(b".firemage-link-"))
}
