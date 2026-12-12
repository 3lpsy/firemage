use super::probes::{is_writable, nearest_existing};
use crate::{Check, Scope};
use firemage_config::Server;
use std::{os::unix::fs::MetadataExt, path::PathBuf};

/// Host facts the storage rules read; egress and local roots only for scopes that use them.
#[derive(Clone, Debug)]
pub struct StorageFacts {
    pub sockets: Result<(), String>,
    /// Whether `egress/`, or its nearest existing directory, is writable. Nothing is created.
    pub is_egress_writable: Option<bool>,
    pub local_roots: Option<Vec<LocalRoot>>,
}

#[derive(Clone, Debug)]
pub struct LocalRoot {
    pub path: PathBuf,
    /// Whether it is a directory, and its owner uid.
    pub metadata: Result<(bool, u32), String>,
}

impl StorageFacts {
    pub fn gather(config: &Server, scope: &Scope) -> Self {
        let egress = config.data_dir().join("egress");
        Self {
            sockets: firemage_runtime_host_checks::ensure_socket_path_fits(&config.data_dir())
                .map_err(|error| error.to_string()),
            is_egress_writable: scope.egress.then(|| {
                nearest_existing(&egress).is_some_and(|dir| dir.is_dir() && is_writable(&dir))
            }),
            local_roots: scope.local.then(|| {
                let roots = config.local_asset_roots.as_deref().unwrap_or_default();
                roots
                    .iter()
                    .map(|path| LocalRoot {
                        path: path.clone(),
                        metadata: std::fs::metadata(path)
                            .map(|meta| (meta.is_dir(), meta.uid()))
                            .map_err(|error| error.to_string()),
                    })
                    .collect()
            }),
        }
    }
}

/// sockets, egress and local-roots rows.
pub fn rules(facts: &StorageFacts, config: &Server, scope: &Scope) -> Vec<Check> {
    let data_dir = config.data_dir();
    let sockets = match &facts.sockets {
        Ok(()) => Check::ok(
            "sockets",
            format!("{} leaves room for VM socket paths", data_dir.display()),
        ),
        Err(error) => Check::fail("sockets", error).with_fix("choose a shorter data_dir"),
    };
    let egress = data_dir.join("egress");
    let egress = match facts.is_egress_writable.filter(|_| scope.egress) {
        None => Check::skip("egress", "no egress policies in scope"),
        Some(true) => Check::ok("egress", format!("{} is writable", egress.display())),
        Some(false) => Check::fail("egress", format!("{} is not writable", egress.display()))
            .with_fix("run Firemage as root or make the data directory writable"),
    };
    vec![sockets, egress, local_roots(facts, scope)]
}

fn local_roots(facts: &StorageFacts, scope: &Scope) -> Check {
    let Some(roots) = facts.local_roots.as_ref().filter(|_| scope.local) else {
        return Check::skip("local-roots", "no local disks in scope");
    };
    const FIX: &str = "set local_asset_roots to existing directories, root-owned for jailed VMs";
    if roots.is_empty() {
        return Check::fail("local-roots", "local disk paths require local_asset_roots")
            .with_fix(FIX);
    }
    let problems: Vec<_> = roots
        .iter()
        .filter_map(|root| {
            let path = root.path.display();
            match &root.metadata {
                Ok((false, _)) => Some(format!("{path} is not a directory")),
                Ok((true, uid)) if scope.jailed && *uid != 0 => {
                    Some(format!("{path} must be root-owned for jailed VMs"))
                }
                Ok(_) => None,
                Err(error) => Some(format!("{path}: {error}")),
            }
        })
        .collect();
    if problems.is_empty() {
        Check::ok("local-roots", format!("{} root(s) ready", roots.len()))
    } else {
        Check::fail("local-roots", problems.join("; ")).with_fix(FIX)
    }
}
