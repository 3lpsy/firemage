use firemage_wire_vm_log::{VmLogFilter, VmLogOrder, VmLogRecord, VmLogSummary};
use std::{io, path::PathBuf};

/// Segments as `(first seq, path)`, oldest first.
pub(crate) type Snapshot = Vec<(u64, PathBuf)>;

/// Up to `limit + 1` matching records in the filter's order, and the cursor for the next page.
pub(crate) fn page(
    snapshot: &Snapshot,
    filter: &VmLogFilter,
) -> io::Result<(Vec<VmLogRecord>, Option<u64>)> {
    let wanted = filter.limit as usize + 1;
    let mut records = Vec::new();
    let order: Vec<usize> = match filter.order {
        VmLogOrder::Asc => (0..snapshot.len()).collect(),
        VmLogOrder::Desc => (0..snapshot.len()).rev().collect(),
    };
    for index in order {
        if !is_in_range(snapshot, index, filter) {
            continue;
        }
        let mut lines = read_records(&snapshot[index].1)?;
        if filter.order == VmLogOrder::Desc {
            lines.reverse();
        }
        records.extend(lines.into_iter().filter(|record| filter.is_match(record)));
        if records.len() >= wanted {
            break;
        }
    }
    records.truncate(wanted);
    let next = (records.len() == wanted).then(|| {
        records.pop();
        records.last().map(|record| record.seq)
    });
    Ok((records, next.flatten()))
}

/// Counts over every segment; see `VmLogSummary` for which filter each count ignores.
pub(crate) fn summary(snapshot: &Snapshot, filter: &VmLogFilter) -> io::Result<VmLogSummary> {
    let filter = filter.without_cursors();
    let (any_source, any_level) = (filter.any_source(), filter.any_level());
    let mut summary = VmLogSummary::default();
    for (_, path) in snapshot {
        for record in read_records(path)? {
            if any_source.is_match(&record) {
                *summary.by_source.entry(record.source).or_default() += 1;
            }
            if any_level.is_match(&record) {
                *summary.by_level.entry(record.level).or_default() += 1;
            }
            if filter.is_match(&record) {
                summary.total += 1;
                summary.first_at = Some(summary.first_at.map_or(record.at, |at| at.min(record.at)));
                summary.last_at = Some(summary.last_at.map_or(record.at, |at| at.max(record.at)));
            }
        }
    }
    Ok(summary)
}

/// Skips a segment the cursor rules out: ascending after N needs a later segment's first
/// record to be past N + 1, descending before N needs the segment to start below N.
fn is_in_range(snapshot: &Snapshot, index: usize, filter: &VmLogFilter) -> bool {
    let first = snapshot[index].0;
    let after = filter.after.is_none_or(|after| {
        snapshot
            .get(index + 1)
            .is_none_or(|(next, _)| *next > after.saturating_add(1))
    });
    after && filter.before.is_none_or(|before| first < before)
}

/// The complete records of one segment. A segment rotated away meanwhile reads as empty; a
/// line torn by a concurrent append is skipped.
fn read_records(path: &PathBuf) -> io::Result<Vec<VmLogRecord>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}
