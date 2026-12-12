/// Every report and aggregate stays under this budget; raw samples are never truncated to fit.
pub const MAX_REPORT: usize = 7 * 1024 * 1024;
