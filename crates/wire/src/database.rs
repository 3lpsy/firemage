use serde::{Deserialize, Serialize};

/// How the server's SQLite database journals writes: a host setting, never a request field.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseJournal {
    /// The rollback journal on one connection, so every read queues behind the current write.
    Delete,
    /// The write-ahead log plus a read-only pool, so API reads never wait for a writer.
    #[default]
    Wal,
}
impl DatabaseJournal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Wal => "wal",
        }
    }
}
impl std::fmt::Display for DatabaseJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl std::str::FromStr for DatabaseJournal {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "delete" => Ok(Self::Delete),
            "wal" => Ok(Self::Wal),
            _ => Err("database-journal must be delete or wal".into()),
        }
    }
}
