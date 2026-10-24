use firemage_mount_types::{Direction, MountStartup, Permissions};
use firemage_wire::AttachmentDefinition;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct MountForm {
    pub mount_id: String,
    pub guest_path: String,
    pub direction: Direction,
    pub read_only: bool,
    pub startup: MountStartup,
    pub uid: String,
    pub gid: String,
    pub file_mode: String,
    pub directory_mode: String,
    pub xattrs: String,
}
impl Default for MountForm {
    fn default() -> Self {
        Self {
            mount_id: String::new(),
            guest_path: String::new(),
            direction: Direction::Bidirectional,
            read_only: false,
            startup: MountStartup::Background,
            uid: String::new(),
            gid: String::new(),
            file_mode: "0644".into(),
            directory_mode: "0755".into(),
            xattrs: String::new(),
        }
    }
}
impl From<AttachmentDefinition> for MountForm {
    fn from(value: AttachmentDefinition) -> Self {
        Self {
            mount_id: value.mount_id,
            guest_path: value.guest_path,
            direction: value.direction,
            read_only: value.read_only,
            startup: value.startup,
            uid: value
                .permissions
                .uid
                .map(|v| v.to_string())
                .unwrap_or_default(),
            gid: value
                .permissions
                .gid
                .map(|v| v.to_string())
                .unwrap_or_default(),
            file_mode: format!("{:04o}", value.permissions.file_mode),
            directory_mode: format!("{:04o}", value.permissions.directory_mode),
            xattrs: value.permissions.xattrs.join("\n"),
        }
    }
}
impl MountForm {
    pub fn attachment(&self) -> Result<AttachmentDefinition, String> {
        fn owner(value: &str, label: &str) -> Result<Option<u32>, String> {
            if value.trim().is_empty() {
                return Ok(None);
            }
            value
                .parse()
                .map(Some)
                .map_err(|_| format!("{label} must be a non-negative integer or blank"))
        }
        fn mode(value: &str) -> Result<u32, String> {
            u32::from_str_radix(value, 8)
                .map_err(|_| "Permissions must be octal, such as 0644".into())
        }
        let value = AttachmentDefinition {
            mount_id: self.mount_id.clone(),
            guest_path: self.guest_path.clone(),
            direction: self.direction,
            read_only: self.read_only,
            startup: self.startup,
            permissions: Permissions {
                uid: owner(&self.uid, "User ID")?,
                gid: owner(&self.gid, "Group ID")?,
                file_mode: mode(&self.file_mode)?,
                directory_mode: mode(&self.directory_mode)?,
                xattrs: self
                    .xattrs
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
        };
        value.ensure_valid()?;
        Ok(value)
    }
}
pub fn from_spec(spec: &Value) -> Vec<MountForm> {
    serde_json::from_value::<Vec<AttachmentDefinition>>(spec["mounts"].clone())
        .unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect()
}
pub fn attachments(forms: &[MountForm]) -> Result<Vec<AttachmentDefinition>, String> {
    let values = forms
        .iter()
        .enumerate()
        .map(|(index, form)| {
            form.attachment()
                .map_err(|error| format!("Mount {}: {error}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    firemage_wire::validate_mount_attachments(&values).map_err(|error| error.to_string())?;
    Ok(values)
}
pub fn apply(spec: &mut Value, forms: &[MountForm], managed_init: bool) -> Result<(), String> {
    spec["mounts"] =
        serde_json::to_value(attachments(forms)?).map_err(|error| error.to_string())?;
    if managed_init {
        spec["mount_init"] = "managed-v1".into();
    } else if let Some(object) = spec.as_object_mut() {
        object.remove("mount_init");
    }
    Ok(())
}
