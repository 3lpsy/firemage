use oci_spec::image::ImageConfiguration;
use serde_json::{Value, json};

pub(crate) fn process(
    image: &ImageConfiguration,
    command_override: Option<&[String]>,
) -> anyhow::Result<Value> {
    if let Some(command) = command_override
        && !(!command.is_empty()
            && !command[0].is_empty()
            && command.iter().all(|arg| !arg.contains('\0')))
    {
        return Err(firemage_errors::invalid!(
            "invalid OCI workload command override"
        ));
    };
    let config = image.config().clone().unwrap_or_default();
    let user = config.user().as_deref().unwrap_or("");
    if !(matches!(
        user,
        "" | "0" | "root" | "0:0" | "root:root" | "root:0" | "0:root"
    )) {
        return Err(firemage_errors::upstream!(
            "OCI non-root USER requires a BYO init"
        ));
    };
    let args: Vec<_> = config
        .entrypoint()
        .iter()
        .flatten()
        .chain(config.cmd().iter().flatten())
        .cloned()
        .collect();
    if !(command_override.is_some() || (!args.is_empty() && !args[0].is_empty())) {
        return Err(firemage_errors::upstream!("OCI image has no command"));
    };
    if !(args.iter().all(|arg| !arg.contains('\0'))) {
        return Err(firemage_errors::upstream!("OCI command contains NUL"));
    };
    let env = config.env().clone().unwrap_or_default();
    for value in &env {
        let (key, _) = value
            .split_once('=')
            .ok_or_else(|| firemage_errors::upstream!("invalid OCI environment"))?;
        if !(!key.is_empty()
            && !key.as_bytes()[0].is_ascii_digit()
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !value.contains('\0'))
        {
            return Err(firemage_errors::upstream!("invalid OCI environment"));
        };
    }
    let cwd = config
        .working_dir()
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or("/");
    if !(cwd.starts_with('/') && !cwd.contains('\0')) {
        return Err(firemage_errors::upstream!(
            "OCI working directory must be absolute"
        ));
    };
    Ok(json!({"args":args,"env":env,"cwd":cwd,"user":{"uid":0,"gid":0}}))
}

#[cfg(test)]
mod tests;
