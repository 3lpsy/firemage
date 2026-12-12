use firemage_wire_vm_log::{VmLogOrder, VmLogPage, VmLogRecord};
use std::collections::VecDeque;

/// Lines the view holds; past this the oldest drop and become loadable again.
pub const MAX_LINES: usize = 2000;
/// Records per read; the newest page opens the view.
pub const PAGE_SIZE: u32 = 500;

/// Loaded records in ascending sequence, plus the cursor of the next older page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogLines {
    records: VecDeque<VmLogRecord>,
    older: Option<u64>,
}

impl LogLines {
    /// The newest page, read newest first.
    pub fn from_page(page: VmLogPage) -> Self {
        Self {
            records: page.records.into_iter().rev().collect(),
            older: page.next,
        }
    }

    /// An older page, read newest first with `before` the current oldest line.
    pub fn prepend_older(&mut self, page: VmLogPage) {
        let first = self.first_seq();
        for record in page.records {
            if first.is_none_or(|first| record.seq < first) {
                self.records.push_front(record);
            }
        }
        self.older = page.next;
    }

    /// A tailed record; repeats and stale records are dropped. Returns whether it was added.
    pub fn append(&mut self, record: VmLogRecord) -> bool {
        if self.last_seq().is_some_and(|last| record.seq <= last) {
            return false;
        }
        self.records.push_back(record);
        while self.records.len() > MAX_LINES {
            self.records.pop_front();
            self.older = self.first_seq();
        }
        true
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn first_seq(&self) -> Option<u64> {
        self.records.front().map(|record| record.seq)
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.records.back().map(|record| record.seq)
    }

    /// Cursor for Load older, while older lines remain.
    pub fn older(&self) -> Option<u64> {
        self.older
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Lines in display order.
    pub fn ordered(&self, order: VmLogOrder) -> Vec<&VmLogRecord> {
        match order {
            VmLogOrder::Asc => self.records.iter().collect(),
            VmLogOrder::Desc => self.records.iter().rev().collect(),
        }
    }
}
