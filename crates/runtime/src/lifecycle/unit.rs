use firemage_trace_context::Operation;
use firemage_wire::VmAction;

/// The traced unit of a requested VM action.
pub(super) fn unit_of(action: &VmAction) -> firemage_trace_context::Operation {
    match action {
        VmAction::Start { .. } | VmAction::Launch => Operation::VmStart,
        VmAction::Prepare => Operation::VmPrepare,
        VmAction::Pause => Operation::VmPause,
        VmAction::Resume => Operation::VmResume,
        VmAction::Shutdown => Operation::VmShutdown,
        VmAction::Restart => Operation::VmRestart,
        VmAction::Stop | VmAction::StopRun { .. } => Operation::VmStop,
        VmAction::Refresh => Operation::VmRefresh,
        VmAction::Snapshot { .. } => Operation::VmSnapshot,
        VmAction::Restore { .. } => Operation::VmRestore,
        VmAction::Metadata { .. } => Operation::VmMetadata,
        VmAction::Rebuild { .. } => Operation::VmRebuild,
    }
}
