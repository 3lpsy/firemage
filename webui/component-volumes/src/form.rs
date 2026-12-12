use firemage_wire::Volume;
use serde_json::Value;

/// One editable volume row. `loaded` is the name the row was read with, so a disk locks only
/// the row that declared it, never a new row typed with the same name.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeForm {
    pub loaded: Option<String>,
    pub name: String,
    pub guest_path: String,
    pub size_mib: String,
}
impl Default for VolumeForm {
    fn default() -> Self {
        Self {
            loaded: None,
            name: String::new(),
            guest_path: String::new(),
            size_mib: "1024".into(),
        }
    }
}
impl From<Volume> for VolumeForm {
    fn from(value: Volume) -> Self {
        Self {
            loaded: Some(value.name.clone()),
            name: value.name,
            guest_path: value.guest_path,
            size_mib: value.size_mib.to_string(),
        }
    }
}
impl VolumeForm {
    pub fn volume(&self) -> Result<Volume, String> {
        let size_mib = self
            .size_mib
            .trim()
            .parse()
            .map_err(|_| "Size must be a whole number of MiB".to_owned())?;
        let value = Volume {
            name: self.name.clone(),
            size_mib,
            guest_path: self.guest_path.clone(),
        };
        value.validate().map_err(|error| error.to_string())?;
        Ok(value)
    }
    /// Whether the row's loaded volume has a disk, which fixes its name and size.
    pub fn is_locked(&self, disks: &[String]) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|loaded| disks.contains(loaded))
    }
}
pub fn from_spec(spec: &Value) -> Vec<VolumeForm> {
    serde_json::from_value::<Vec<Volume>>(spec["volumes"].clone())
        .unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect()
}
/// Typed volumes with errors prefixed "Volume n:", then the server's list rules.
pub fn volumes(forms: &[VolumeForm]) -> Result<Vec<Volume>, String> {
    let values = forms
        .iter()
        .enumerate()
        .map(|(index, form)| {
            form.volume()
                .map_err(|error| format!("Volume {}: {error}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    firemage_wire::validate_volumes(&values).map_err(|error| error.to_string())?;
    Ok(values)
}
/// Writes the rows into `spec`; no rows removes `volumes`, as a saved spec omits it.
pub fn apply(spec: &mut Value, forms: &[VolumeForm]) -> Result<(), String> {
    let values = volumes(forms)?;
    if values.is_empty() {
        if let Some(object) = spec.as_object_mut() {
            object.remove("volumes");
        }
    } else {
        spec["volumes"] = serde_json::to_value(values).map_err(|error| error.to_string())?;
    }
    Ok(())
}
pub fn summary(forms: &[VolumeForm]) -> String {
    format!("{} volumes", forms.len())
}
