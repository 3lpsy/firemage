use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageQuery {
    pub page: u64,
    pub per_page: u64,
    pub search: String,
    pub refresh: bool,
}
impl Default for PageQuery {
    fn default() -> Self {
        Self {
            page: 1,
            per_page: 10,
            search: String::new(),
            refresh: false,
        }
    }
}
impl PageQuery {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            (1..=u32::MAX as u64).contains(&self.page),
            "page is out of range"
        );
        firemage_errors::ensure_valid!(
            [10, 25, 50, 100, 200, 500].contains(&self.per_page),
            "per_page must be 10, 25, 50, 100, 200 or 500"
        );
        firemage_errors::ensure_valid!(
            self.search.len() <= 256 && !self.search.chars().any(char::is_control),
            "search must contain at most 256 bytes without control characters"
        );
        Ok(())
    }
    pub fn current(&self, total: u64) -> u64 {
        self.page.min(total.div_ceil(self.per_page.max(1)).max(1))
    }
    pub fn offset(&self, total: u64) -> u64 {
        (self.current(total) - 1) * self.per_page
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub resource_total: u64,
    pub page: u64,
    pub per_page: u64,
}
impl<T> Page<T> {
    pub fn new(items: Vec<T>, total: u64, resource_total: u64, query: &PageQuery) -> Self {
        Self {
            items,
            total,
            resource_total,
            page: query.current(total),
            per_page: query.per_page,
        }
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct VmInventorySummary {
    pub running: u64,
    pub vcpus: u64,
    pub memory_mib: u64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VmPage {
    #[serde(flatten)]
    pub records: Page<crate::Vm>,
    pub summary: VmInventorySummary,
}
#[cfg(test)]
mod tests;
