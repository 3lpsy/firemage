use super::{BluetoothAuthority, graph};
use firemage_hardware_bluetooth::{
    BluetoothBroker, BluetoothFuture, BluetoothReply, BluetoothRequest,
};
impl BluetoothBroker for BluetoothAuthority {
    fn denied(&self) {
        use firemage_hardware_types::{HardwareMethod, HardwareOperation, HardwareVerdict};
        let mut activity = crate::monitor::Activity::new(
            self.sink.clone(),
            HardwareMethod::Bluetooth,
            HardwareOperation::Denied,
            None,
            None,
        );
        activity.value.verdict = HardwareVerdict::Denied;
    }
    fn request(&self, request: BluetoothRequest) -> BluetoothFuture<'_> {
        Box::pin(async move {
            use firemage_hardware_types::{
                HardwareMethod as Method, HardwareOperation as Operation, HardwareVerdict,
            };
            let (operation, handle) = match &request {
                BluetoothRequest::Objects => (Operation::List, None),
                BluetoothRequest::Discover { adapter, .. }
                | BluetoothRequest::SetDiscoveryFilter { adapter, .. } => {
                    (Operation::Discover, Some(adapter))
                }
                BluetoothRequest::Connect { device } => (Operation::Connect, Some(device)),
                BluetoothRequest::Disconnect { device } => (Operation::Disconnect, Some(device)),
                BluetoothRequest::Read { object, .. } => (Operation::Read, Some(object)),
                BluetoothRequest::Write { object, .. } => (Operation::Write, Some(object)),
                BluetoothRequest::Notify { object, .. } => (Operation::Notify, Some(object)),
            };
            let device = handle.and_then(|handle| {
                graph::graph(&self.inventory.read().unwrap(), &self.grants)
                    .ok()
                    .and_then(|(_, handles)| handles.get(handle).and_then(|target| target.device))
            });
            let mut activity = crate::monitor::Activity::new(
                self.sink.clone(),
                Method::Bluetooth,
                operation,
                device,
                None,
            );
            let written = if let BluetoothRequest::Write { value, .. } = &request {
                value.len() as u64
            } else {
                0
            };
            let result = self.execute(request).await;
            match &result {
                Ok(BluetoothReply::Bytes(value)) => activity.value.bytes_down = value.len() as u64,
                Ok(_) => activity.value.bytes_up = written,
                Err(error) => {
                    activity.value.verdict =
                        if firemage_hardware_bluetooth::BluetoothFailure::from_error(error)
                            == firemage_hardware_bluetooth::BluetoothFailure::Busy
                        {
                            HardwareVerdict::Busy
                        } else if self.fence.ensure_open().is_err() {
                            HardwareVerdict::Revoked
                        } else {
                            HardwareVerdict::Denied
                        }
                }
            };
            result
        })
    }
}
