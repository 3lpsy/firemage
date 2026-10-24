use std::ops::Range;

pub(super) const SIZES: [usize; 6] = [10, 25, 50, 100, 200, 500];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageState {
    pub page: usize,
    pub size: usize,
}

impl Default for PageState {
    fn default() -> Self {
        Self { page: 1, size: 10 }
    }
}

impl PageState {
    pub fn with_size(size: usize) -> Self {
        Self {
            size: if SIZES.contains(&size) { size } else { 10 },
            ..Self::default()
        }
    }

    pub fn pages(self, count: usize) -> usize {
        count.div_ceil(self.size.max(1)).max(1)
    }

    pub fn current(self, count: usize) -> usize {
        self.page.clamp(1, self.pages(count))
    }

    pub fn range(self, count: usize) -> Range<usize> {
        let start = (self.current(count) - 1).saturating_mul(self.size);
        start.min(count)..start.saturating_add(self.size).min(count)
    }

    /// A bounded set of page buttons; absent numbers become ellipses in the pager.
    pub(super) fn buttons(self, count: usize) -> Vec<usize> {
        let last = self.pages(count);
        let current = self.current(count);
        if last <= 7 {
            return (1..=last).collect();
        }
        let start = current.saturating_sub(2).max(2).min(last - 4);
        let end = start.saturating_add(4).min(last - 1);
        let mut pages = vec![1];
        pages.extend(start..=end);
        pages.push(last);
        pages
    }
}
