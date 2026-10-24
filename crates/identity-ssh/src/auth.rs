use crate::{Policy, Reader};
use firemage_identity_worker::Reason;
use firemage_managed_identity_types::IdentityPurpose;

pub(crate) fn validate(
    policy: &Policy,
    bytes: &[u8],
    flags: u32,
    binding: Option<(&[u8], &[u8])>,
) -> anyhow::Result<crate::SignDetails> {
    let mut key = Reader::new(&policy.key)?;
    let algorithm = key.text()?;
    let is_rsa = algorithm == "ssh-rsa" || algorithm == "ssh-rsa-cert-v01@openssh.com";
    anyhow::ensure!(
        if is_rsa {
            flags == 2 || flags == 4
        } else {
            flags == 0
        },
        Reason::AlgorithmNotPermitted
    );
    if policy.purpose == IdentityPurpose::GitSigning {
        anyhow::ensure!(bytes.starts_with(b"SSHSIG"), Reason::PurposeMismatch);
        let mut reader = Reader::new(&bytes[6..])?;
        anyhow::ensure!(reader.text()? == "git", Reason::PurposeMismatch);
        anyhow::ensure!(
            reader.string()?.is_empty(),
            "unsupported SSHSIG reserved data"
        );
        let length = match reader.text()? {
            "sha256" => 32,
            "sha512" => 64,
            _ => anyhow::bail!("unsupported Git signature hash"),
        };
        anyhow::ensure!(
            reader.string()?.len() == length,
            "invalid Git signature digest length"
        );
        reader.ensure_end()?;
        return Ok(crate::SignDetails {
            remote_user: None,
            destination_verified: false,
        });
    }
    let mut reader = Reader::new(bytes)?;
    let session = reader.string()?;
    anyhow::ensure!(
        (16..=128).contains(&session.len()),
        "invalid SSH session identifier"
    );
    anyhow::ensure!(
        reader.byte()? == 50,
        "credential signs SSH user authentication only"
    );
    let user = reader.text()?;
    anyhow::ensure!(
        policy.users.iter().any(|value| value == user),
        Reason::UserNotPermitted
    );
    anyhow::ensure!(
        reader.text()? == "ssh-connection",
        "unsupported SSH authentication service"
    );
    let method = reader.text()?;
    let host_bound = method == "publickey-hostbound-v00@openssh.com";
    anyhow::ensure!(
        host_bound || (method == "publickey" && !policy.require_host_bound),
        Reason::HostBoundRequired
    );
    anyhow::ensure!(
        reader.byte()? == 1,
        "SSH authentication signature flag is missing"
    );
    let requested_algorithm = reader.text()?;
    let expected = if is_rsa {
        format!(
            "rsa-sha2-{}{}",
            if flags == 2 { "256" } else { "512" },
            if algorithm.contains("-cert-") {
                "-cert-v01@openssh.com"
            } else {
                ""
            }
        )
    } else {
        algorithm.to_owned()
    };
    anyhow::ensure!(
        requested_algorithm == expected,
        Reason::AlgorithmNotPermitted
    );
    anyhow::ensure!(reader.string()? == policy.key, Reason::PurposeMismatch);
    if host_bound {
        let (bound_session, bound_host) =
            binding.ok_or_else(|| anyhow::anyhow!(Reason::SessionMismatch))?;
        anyhow::ensure!(
            session == bound_session && reader.string()? == bound_host,
            Reason::SessionMismatch
        );
    } else if let Some((bound_session, _)) = binding {
        anyhow::ensure!(session == bound_session, Reason::SessionMismatch);
    }
    reader.ensure_end()?;
    Ok(crate::SignDetails {
        remote_user: Some(user.into()),
        destination_verified: host_bound,
    })
}
