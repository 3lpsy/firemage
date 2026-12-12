use firemage_wire::ManifestPending;

/// Whether a section writes its changes or only reports them; `Plan` writes nothing, records
/// the action apply would take, and counts `pending` uploads as about to be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode<'a> {
    Apply,
    Plan(&'a ManifestPending),
}
impl Mode<'_> {
    pub fn is_plan(self) -> bool {
        matches!(self, Self::Plan(_))
    }

    pub fn is_pending_asset(self, alias: &str) -> bool {
        matches!(self, Self::Plan(pending) if pending.assets.contains(alias))
    }

    pub fn is_pending_kernel(self, name: &str) -> bool {
        matches!(self, Self::Plan(pending) if pending.kernels.contains(name))
    }
}
