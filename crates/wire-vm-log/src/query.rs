use crate::{VmLogLevel, VmLogRecord, VmLogSource};
use serde::{Deserialize, Serialize};

pub const VM_LOG_DEFAULT_LIMIT: u32 = 200;
pub const VM_LOG_MAX_LIMIT: u32 = 1000;
pub const VM_LOG_MAX_SEARCH: usize = 256;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmLogOrder {
    Asc,
    /// Newest first, the default.
    #[default]
    Desc,
}

/// The query string of a VM log read or stream, as sent. `validate` parses it into a filter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VmLogQuery {
    /// Comma-separated sources; absent or empty means every source.
    pub source: Option<String>,
    /// Minimum level; absent means debug, everything stored.
    pub level: Option<VmLogLevel>,
    pub order: Option<VmLogOrder>,
    /// Case-insensitive text in the message or a field value.
    pub q: Option<String>,
    /// Inclusive bounds in milliseconds since the epoch.
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// Sequence cursors: records after or before this one.
    pub after: Option<u64>,
    pub before: Option<u64>,
    pub limit: Option<u32>,
}

/// A validated query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmLogFilter {
    /// Empty means every source.
    pub sources: Vec<VmLogSource>,
    pub level: VmLogLevel,
    pub order: VmLogOrder,
    /// Lowercase search text; empty matches everything.
    pub text: String,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub after: Option<u64>,
    pub before: Option<u64>,
    pub limit: u32,
}

impl VmLogQuery {
    pub fn validate(&self) -> anyhow::Result<VmLogFilter> {
        let sources = match self.source.as_deref().filter(|text| !text.is_empty()) {
            None => Vec::new(),
            Some(text) => text
                .split(',')
                .map(|name| {
                    VmLogSource::parse(name.trim())
                        .ok_or_else(|| firemage_errors::invalid!("unknown log source"))
                })
                .collect::<anyhow::Result<_>>()?,
        };
        let text = self.q.clone().unwrap_or_default();
        firemage_errors::ensure_valid!(
            text.chars().count() <= VM_LOG_MAX_SEARCH && !text.contains('\0'),
            "search text must be at most {VM_LOG_MAX_SEARCH} characters"
        );
        firemage_errors::ensure_valid!(
            self.since.is_none_or(|v| v >= 0) && self.until.is_none_or(|v| v >= 0),
            "time bounds must be non-negative"
        );
        firemage_errors::ensure_valid!(
            match (self.since, self.until) {
                (Some(since), Some(until)) => since <= until,
                _ => true,
            },
            "since must not be after until"
        );
        firemage_errors::ensure_valid!(
            self.limit
                .is_none_or(|limit| (1..=VM_LOG_MAX_LIMIT).contains(&limit)),
            "limit must be 1-{VM_LOG_MAX_LIMIT}"
        );
        Ok(VmLogFilter {
            sources,
            level: self.level.unwrap_or(VmLogLevel::Debug),
            order: self.order.unwrap_or_default(),
            text: text.to_lowercase(),
            since: self.since,
            until: self.until,
            after: self.after,
            before: self.before,
            limit: self.limit.unwrap_or(VM_LOG_DEFAULT_LIMIT),
        })
    }
}

impl VmLogFilter {
    /// Whether `record` passes every filter, cursors included.
    pub fn is_match(&self, record: &VmLogRecord) -> bool {
        record.level >= self.level
            && (self.sources.is_empty() || self.sources.contains(&record.source))
            && self.since.is_none_or(|since| record.at >= since)
            && self.until.is_none_or(|until| record.at <= until)
            && self.after.is_none_or(|after| record.seq > after)
            && self.before.is_none_or(|before| record.seq < before)
            && record.is_text_match(&self.text)
    }
}

impl VmLogFilter {
    /// The same filter for every source, for the per-source counts.
    pub fn any_source(&self) -> Self {
        Self {
            sources: Vec::new(),
            ..self.clone()
        }
    }

    /// The same filter at every level, for the per-level counts.
    pub fn any_level(&self) -> Self {
        Self {
            level: VmLogLevel::Debug,
            ..self.clone()
        }
    }

    /// The same filter without cursors, for counts over the whole log.
    pub fn without_cursors(&self) -> Self {
        Self {
            after: None,
            before: None,
            ..self.clone()
        }
    }
}
