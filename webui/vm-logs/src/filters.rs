use firemage_webui_component_log_view::Edge;
use firemage_webui_provider_api::encode;
use firemage_wire_vm_log::{VM_LOG_MAX_SEARCH, VmLogLevel, VmLogOrder, VmLogSource};
use std::collections::BTreeSet;

/// The filter row. The API applies it; the fragment carries what differs from the defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFilters {
    /// Empty means every source.
    pub sources: BTreeSet<VmLogSource>,
    pub level: VmLogLevel,
    pub order: VmLogOrder,
    pub q: String,
    /// Inclusive bounds in milliseconds since the epoch.
    pub since: Option<i64>,
    pub until: Option<i64>,
}

impl Default for LogFilters {
    fn default() -> Self {
        Self {
            sources: BTreeSet::new(),
            level: VmLogLevel::Error,
            order: VmLogOrder::Asc,
            q: String::new(),
            since: None,
            until: None,
        }
    }
}

pub fn order_name(order: VmLogOrder) -> &'static str {
    match order {
        VmLogOrder::Asc => "asc",
        VmLogOrder::Desc => "desc",
    }
}

fn parse_level(text: &str) -> Option<VmLogLevel> {
    VmLogLevel::ALL
        .into_iter()
        .find(|level| level.as_str() == text)
}

impl LogFilters {
    /// Oldest first follows at the bottom, newest first at the top.
    pub fn edge(&self) -> Edge {
        match self.order {
            VmLogOrder::Asc => Edge::Bottom,
            VmLogOrder::Desc => Edge::Top,
        }
    }

    pub fn is_source_shown(&self, source: VmLogSource) -> bool {
        self.sources.is_empty() || self.sources.contains(&source)
    }

    /// Toggles one of the `listed` sources; selecting them all goes back to every source.
    pub fn toggle_source(&mut self, source: VmLogSource, listed: &[VmLogSource]) {
        if self.sources.is_empty() {
            self.sources = listed.iter().copied().filter(|s| *s != source).collect();
        } else if !self.sources.remove(&source) {
            self.sources.insert(source);
        }
        if listed.iter().all(|s| self.sources.contains(s)) {
            self.sources.clear();
        }
    }

    /// `explicit` spells out level and order even at their defaults, as the API reads them.
    fn pairs(&self, explicit: bool) -> Vec<String> {
        let mut pairs = Vec::new();
        if !self.sources.is_empty() {
            let names: Vec<_> = self.sources.iter().map(|s| s.as_str()).collect();
            pairs.push(format!("source={}", names.join(",")));
        }
        let defaults = Self::default();
        if explicit || self.level != defaults.level {
            pairs.push(format!("level={}", self.level.as_str()));
        }
        if explicit || self.order != defaults.order {
            pairs.push(format!("order={}", order_name(self.order)));
        }
        let q = self.q.trim();
        if !q.is_empty() {
            pairs.push(format!("q={}", encode(q)));
        }
        for (name, value) in [("since", self.since), ("until", self.until)] {
            if let Some(value) = value {
                pairs.push(format!("{name}={value}"));
            }
        }
        pairs
    }

    /// The read, summary, export and stream query, without cursors.
    pub fn api_query(&self) -> String {
        self.pairs(true).join("&")
    }

    /// The fragment query; empty at the defaults.
    pub fn hash_query(&self) -> String {
        self.pairs(false).join("&")
    }

    /// Reads a fragment query, skipping any part that does not parse.
    pub fn from_query(query: &str) -> Self {
        let mut filters = Self::default();
        for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
            let value = decode(value);
            match name {
                "source" => {
                    filters.sources = value.split(',').filter_map(VmLogSource::parse).collect();
                }
                "level" => filters.level = parse_level(&value).unwrap_or(filters.level),
                "order" if value == "desc" => filters.order = VmLogOrder::Desc,
                "order" if value == "asc" => filters.order = VmLogOrder::Asc,
                "q" => filters.q = value.chars().take(VM_LOG_MAX_SEARCH).collect(),
                "since" => filters.since = value.parse().ok().filter(|v: &i64| *v >= 0),
                "until" => filters.until = value.parse().ok().filter(|v: &i64| *v >= 0),
                _ => {}
            }
        }
        filters
    }
}

/// Percent-decoding for fragment values; malformed escapes stay as written.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                index += 1;
            }
            (byte, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
