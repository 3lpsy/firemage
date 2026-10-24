use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Parent {
    RawInitialize {
        generation: u64,
        devid: u32,
        length: u32,
        observed: firemage_usbip_protocol::LayoutObservation,
    },
    RawCounters,
    RawKernel,
    RawGuest,
    RawLayout {
        request: u64,
        observed: firemage_usbip_protocol::LayoutObservation,
    },
    Initialize {
        generation: u64,
        bluetooth_uid: Option<u32>,
    },
    Open {
        connection: u64,
        domain: SocketDomain,
    },
    Close {
        connection: u64,
    },
    Reply {
        request: u64,
        kind: ReplyKind,
    },
    Event {
        connection: u64,
        length: u32,
    },
    BluetoothReply {
        request: u64,
        length: u32,
    },
    BluetoothDenied {
        request: u64,
        reason: firemage_hardware_bluetooth::BluetoothFailure,
    },
    BluetoothEvent {
        length: u32,
    },
    Shutdown,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ReplyKind {
    Value { length: u32 },
    Connected,
    Listen { length: u32 },
    Denied,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Worker {
    RawObserve {
        request: u64,
    },
    RawClosed {
        status: crate::usbip::RawUsbWorkerStatus,
    },
    Ready,
    BluetoothRequest {
        request: u64,
        length: u32,
    },
    Request {
        connection: u64,
        request: u64,
        operation: firemage_hardware_usbmuxd::UsbmuxdRequest,
    },
    Closed {
        connection: u64,
        bytes_up: u64,
        bytes_down: u64,
    },
    Denied {
        connection: u64,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum SocketDomain {
    Tcp,
    Unix,
}
