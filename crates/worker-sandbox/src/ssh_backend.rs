use std::{collections::BTreeSet, fs::File, io, path::Path};
pub(crate) struct SshBackend {
    pub executable: File,
    pub passwd: File,
    pub group: File,
    pub libraries: BTreeSet<String>,
}
impl SshBackend {
    pub fn prepare(uid: u32, gid: u32) -> io::Result<Self> {
        let path = Path::new("/usr/bin/ssh-agent");
        let executable = File::open(path)?;
        let metadata = executable.metadata()?;
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 || !metadata.is_file() {
            return Err(io::Error::other(
                "OpenSSH agent must be a root-owned system executable",
            ));
        }
        Ok(Self {
            executable,
            passwd: crate::private_bus::sealed_file(
                format!("worker:x:{uid}:{gid}:worker:/:/nonexistent\n").as_bytes(),
            )?,
            group: crate::private_bus::sealed_file(format!("worker:x:{gid}:\n").as_bytes())?,
            libraries: crate::libraries::resolve(path)?,
        })
    }
}
