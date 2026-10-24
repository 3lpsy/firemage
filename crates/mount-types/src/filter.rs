use serde::{Deserialize, Serialize};

pub fn default_include_patterns() -> Vec<String> {
    vec!["**".into()]
}

pub fn is_default_include_patterns(patterns: &[String]) -> bool {
    patterns == ["**"]
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountFilter {
    #[serde(default = "default_include_patterns")]
    pub include: Vec<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
}
impl Default for MountFilter {
    fn default() -> Self {
        Self {
            include: default_include_patterns(),
            ignore: Vec::new(),
        }
    }
}
impl MountFilter {
    /// These spellings change selection under ordered ignore semantics.
    pub fn is_ordered_ignore_required(&self) -> bool {
        self.ignore
            .iter()
            .any(|pattern| pattern.starts_with('!') || pattern.starts_with("\\!"))
    }
    pub fn ensure_valid(&self) -> Result<(), String> {
        ensure_include_patterns(&self.include)?;
        ensure_ignore_patterns(&self.ignore)?;
        Ok(())
    }
}

pub fn ensure_include_patterns(patterns: &[String]) -> Result<(), String> {
    if patterns.len() > 128
        || patterns
            .iter()
            .any(|p| p.trim_end_matches('/').is_empty() || p.len() > 1024 || p.contains('\0'))
    {
        return Err("mount filters allow up to 128 nonempty patterns, each at most 1024 bytes and without NUL bytes".into());
    }
    Ok(())
}

pub fn ensure_ignore_patterns(patterns: &[String]) -> Result<(), String> {
    ensure_include_patterns(patterns)?;
    if patterns.iter().any(|p| {
        p.strip_prefix('!')
            .is_some_and(|p| p.trim_end_matches('/').is_empty())
    }) {
        return Err("an exclude exception needs a pattern after !, for example !ios/build/device-testing.zip".into());
    }
    Ok(())
}
impl crate::MountDefinition {
    pub fn filter(&self) -> MountFilter {
        MountFilter {
            include: self.include.clone(),
            ignore: self.ignore.clone(),
        }
    }
}
impl crate::GuestAttachmentConfig {
    pub fn filter(&self) -> MountFilter {
        MountFilter {
            include: self.include.clone(),
            ignore: self.ignore.clone(),
        }
    }
}

#[cfg(test)]
#[path = "tests/filter_tests.rs"]
mod tests;
