use firemage_wire::VmChangedField;

/// An edit the VM's current state cannot take; nothing was saved. `vm update` shows the
/// message; manifest apply reports the VM pending.
#[derive(Debug)]
pub struct VmUpdateDeferred {
    pub fields: Vec<String>,
    pub reason: String,
}

impl VmUpdateDeferred {
    pub(crate) fn error(
        fields: &[VmChangedField],
        reason: impl std::fmt::Display,
    ) -> anyhow::Error {
        Self {
            fields: fields.iter().map(|field| field.field.clone()).collect(),
            reason: reason.to_string(),
        }
        .into()
    }
}

impl std::fmt::Display for VmUpdateDeferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for VmUpdateDeferred {}

/// Marks a state refusal raised before anything is saved as deferred, keeping its text.
pub(crate) trait Defer<T> {
    fn or_defer(self, fields: &[VmChangedField]) -> anyhow::Result<T>;
}

impl<T> Defer<T> for anyhow::Result<T> {
    fn or_defer(self, fields: &[VmChangedField]) -> anyhow::Result<T> {
        self.map_err(|error| VmUpdateDeferred::error(fields, format!("{error:#}")))
    }
}
