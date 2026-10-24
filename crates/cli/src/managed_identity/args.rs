use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum Command {
    List,
    Get {
        name: String,
    },
    /// Import a protected key or generate a key without exporting its private material.
    Import(Material),
    /// Inspect material without storing it.
    Validate(Material),
    Rotate {
        name: String,
        #[command(flatten)]
        material: Material,
    },
    /// Install a certificate for the existing protected key.
    Certificate {
        name: String,
        #[arg(long, conflicts_with = "asset", required_unless_present = "asset")]
        file: Option<PathBuf>,
        #[arg(long)]
        asset: Option<String>,
        /// Prompt on the terminal for the encrypted key's passphrase.
        #[arg(long)]
        passphrase: bool,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Delete {
        name: String,
    },
    Usage {
        name: String,
    },
    Unlock {
        name: String,
        #[arg(long, required = true)]
        vm: Vec<String>,
        #[arg(long, default_value_t = 3600)]
        seconds: u64,
    },
    Lock {
        name: String,
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        vm: Vec<String>,
        /// Administrator: lock every VM using this credential.
        #[arg(long)]
        all: bool,
    },
    Check {
        name: String,
        #[arg(long)]
        vm: String,
        #[arg(long)]
        alias: String,
        /// Attempt outbound authentication, rather than checking readiness only.
        #[arg(long)]
        authenticate: bool,
    },
    Grants {
        vm: String,
    },
    Grant(Grant),
    Revoke {
        vm: String,
        alias: String,
    },
    /// Download a public key, certificate or CSR. Private material cannot be downloaded.
    Public {
        name: String,
        #[arg(long)]
        role: String,
        #[arg(long)]
        output: PathBuf,
    },
    Events {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        vm: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u64,
        #[arg(long, default_value_t = 25)]
        per_page: u64,
    },
}

#[derive(Args)]
#[group(skip)]
#[command(group = clap::ArgGroup::new("identity_material")
    .required(true).args(["file", "secret", "generate"]))]
pub struct Material {
    #[arg(long)]
    pub alias: String,
    #[arg(long, default_value = "")]
    pub description: String,
    #[arg(long, value_parser = ["ssh_auth", "git_signing", "https_client"])]
    pub purpose: String,
    /// Private key or PKCS#12 file; '-' reads bounded stdin.
    #[arg(long)]
    pub file: Option<PathBuf>,
    /// Import from an existing named secret.
    #[arg(long)]
    pub secret: Option<String>,
    #[arg(long, value_parser = ["ed25519", "rsa3072", "rsa4096", "ecdsa_p256", "ecdsa_p384", "ecdsa_p521"])]
    pub generate: Option<String>,
    /// Common name for a generated HTTPS certificate signing request.
    #[arg(long, requires = "generate", conflicts_with_all = ["file", "secret"])]
    pub common_name: Option<String>,
    #[arg(long, conflicts_with = "certificate_asset")]
    pub certificate: Option<PathBuf>,
    #[arg(long)]
    pub certificate_asset: Option<String>,
    /// Prompt on the terminal; never pass the passphrase in argv.
    #[arg(long)]
    pub passphrase: bool,
    /// Require an operator to unlock this encrypted key for each VM.
    #[arg(long, conflicts_with = "generate")]
    pub manual_unlock: bool,
}

#[derive(Args)]
pub struct Grant {
    pub name: String,
    #[arg(long)]
    pub vm: String,
    #[arg(long)]
    pub alias: String,
    /// Server trust alias or ID, required for SSH authentication.
    #[arg(long)]
    pub trust: Option<String>,
    #[arg(long)]
    pub user: Vec<String>,
    /// Disable SSH destination verification for this VM grant.
    #[arg(long)]
    pub allow_unbound: bool,
    /// Configure Git to sign with this grant.
    #[arg(long)]
    pub configure_git: bool,
}

#[derive(Subcommand)]
pub enum TrustCommand {
    List,
    Get {
        name: String,
    },
    /// Read public trust settings from TOML; --material contains known_hosts or CA PEM.
    Create {
        file: PathBuf,
        #[arg(long)]
        material: Option<PathBuf>,
    },
    /// Replace trust only if its current fingerprints match the explicitly supplied pins.
    Update {
        name: String,
        file: PathBuf,
        #[arg(long)]
        material: Option<PathBuf>,
        #[arg(long)]
        expected_fingerprint: Vec<String>,
    },
    Delete {
        name: String,
    },
}
