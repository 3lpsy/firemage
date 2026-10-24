#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CaptureReason {
    Boot,
    Recovery,
    MonitoringEnabled,
    MonitoringLevelChanged,
}
impl CaptureReason {
    pub(super) fn marker(self, persistent: bool) -> Option<&'static str> {
        match self {
            Self::Boot if persistent => Some("boot"),
            Self::Boot | Self::Recovery => None,
            Self::MonitoringEnabled => Some("monitoring-enabled"),
            Self::MonitoringLevelChanged => Some("monitoring-level-changed"),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum CaptureStopReason {
    #[default]
    VmStopped,
    MonitoringDisabled,
    MonitoringLevelChanged,
}
impl CaptureStopReason {
    pub(super) fn marker(self, persistent: bool) -> Option<&'static str> {
        match self {
            Self::VmStopped if persistent => Some("stop"),
            Self::VmStopped | Self::MonitoringLevelChanged => None,
            Self::MonitoringDisabled => Some("monitoring-disabled"),
        }
    }
    pub(super) fn websocket(self) -> firemage_wire::WebSocketTermination {
        use firemage_wire::WebSocketTermination;
        match self {
            Self::VmStopped => WebSocketTermination::CaptureStopped,
            Self::MonitoringDisabled => WebSocketTermination::MonitoringDisabled,
            Self::MonitoringLevelChanged => WebSocketTermination::MonitoringLevelChanged,
        }
    }
}
