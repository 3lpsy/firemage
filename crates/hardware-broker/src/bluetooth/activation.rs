use super::HostBluetoothBackend;

/// An interrupted activation has an unknown host outcome; closing its bus releases owned sessions.
pub(super) struct Activation<'a> {
    backend: &'a HostBluetoothBackend,
    settled: bool,
}
impl<'a> Activation<'a> {
    pub fn new(backend: &'a HostBluetoothBackend) -> Self {
        Self {
            backend,
            settled: false,
        }
    }
    pub fn commit(&mut self) {
        self.settled = true;
    }
    pub fn rejected(&mut self, error: &anyhow::Error) {
        if matches!(
            error.downcast_ref::<zbus::Error>(),
            Some(zbus::Error::MethodError(..))
        ) {
            self.settled = true;
        }
    }
}
impl Drop for Activation<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.backend.revoke();
        }
    }
}
