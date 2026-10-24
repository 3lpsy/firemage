use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A nonempty, byte-preserving path relative to one mount root.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct RelativePath(Vec<u8>);

impl std::borrow::Borrow<[u8]> for RelativePath {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl RelativePath {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Result<Self, String> {
        let bytes = bytes.into();
        if bytes.is_empty() || bytes.len() > 4096 || bytes.contains(&0) {
            return Err("mount path is empty, oversized, or contains NUL".into());
        }
        let mut depth = 0;
        for part in bytes.split(|b| *b == b'/') {
            depth += 1;
            if part.is_empty() || part == b"." || part == b".." || part.len() > 255 {
                return Err("mount path contains an invalid component".into());
            }
        }
        if depth > 128 {
            return Err("mount path exceeds depth limit".into());
        }
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn depth(&self) -> usize {
        self.0.split(|b| *b == b'/').count()
    }

    pub fn is_descendant_of(&self, parent: &Self) -> bool {
        self.0.starts_with(&parent.0) && self.0.get(parent.0.len()) == Some(&b'/')
    }

    pub fn ensure_safe_link(&self, target: &[u8]) -> Result<(), String> {
        if target.is_empty() {
            return Err("symlink target is empty".into());
        }
        if target.len() > 4096 {
            return Err("symlink target exceeds 4096 bytes".into());
        }
        if target[0] == b'/' {
            return Err("symlink target must be relative when sent to another endpoint".into());
        }
        if target.contains(&0) {
            return Err("symlink target contains an invalid NUL byte".into());
        }
        let mut depth = self.depth() - 1;
        for part in target.split(|b| *b == b'/') {
            if part.len() > 255 {
                return Err("symlink target has a path component longer than 255 bytes".into());
            }
            match part {
                b".." => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or("symlink target points outside this mount")?
                }
                b"." | b"" => (),
                _ => {
                    depth += 1;
                    if depth > 128 {
                        return Err("symlink target exceeds 128 directory levels".into());
                    }
                }
            }
        }
        Ok(())
    }
}

/// Escapes control and non-ASCII bytes so a path is safe to show in errors and logs.
impl std::fmt::Display for RelativePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0.escape_ascii())
    }
}

impl Serialize for RelativePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for RelativePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > 8192 {
            return Err(serde::de::Error::custom("mount path too long"));
        }
        let bytes = hex::decode(&encoded).map_err(serde::de::Error::custom)?;
        if encoded != hex::encode(&bytes) {
            return Err(serde::de::Error::custom("noncanonical mount path"));
        }
        Self::new(bytes).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confines_paths_and_links() {
        for path in [b"/a".as_slice(), b"a/../b", b"a//b", b".", b"a\0b"] {
            assert!(RelativePath::new(path).is_err());
        }
        let path = RelativePath::new(b"dir/link".as_slice()).unwrap();
        assert!(path.ensure_safe_link(b"../file").is_ok());
        assert!(path.ensure_safe_link(b"../../outside").is_err());
        let bytes = RelativePath::new(vec![255, b'/', 254]).unwrap();
        assert_eq!(
            serde_json::from_str::<RelativePath>(&serde_json::to_string(&bytes).unwrap()).unwrap(),
            bytes
        );
    }
    #[test]
    fn display_escapes_terminal_control_bytes() {
        let path = RelativePath::new(b"dir/\x1b[2Jsock".to_vec()).unwrap();
        assert_eq!(path.to_string(), "dir/\\x1b[2Jsock");
    }
}
