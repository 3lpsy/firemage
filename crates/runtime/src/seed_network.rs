use anyhow::Context;
use firemage_wire::{
    BootFile, FileEncoding, NetworkAttachment, NetworkSetup, NetworkSpec, SetupAddress,
};

pub(crate) fn files(
    network: &NetworkSpec,
    attachment: &NetworkAttachment,
    gateway_mac: Option<&str>,
    helper: &str,
) -> anyhow::Result<Vec<BootFile>> {
    let identity = network.identity(attachment)?;
    let primary = identity.primary().gateway();
    let (script, setup) = if attachment.address6.is_some() {
        let setup = NetworkSetup {
            interface: "eth0".into(),
            gateway_mac: gateway_mac
                .context("missing resolved TAP MAC for IPv6 seed")?
                .into(),
            addresses: identity
                .pairs()
                .iter()
                .map(|pair| {
                    Ok(SetupAddress {
                        guest: pair.guest(),
                        gateway: pair.gateway(),
                        prefix: if pair.is_ipv6() {
                            128
                        } else {
                            network
                                .subnet
                                .context("IPv4 pair requires an IPv4 subnet")?
                                .prefix_len()
                        },
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?,
        };
        setup.ensure_valid()?;
        (
            format!(
                "set -eu\nif [ ! -x {helper} ]; then printf '[firemage] install a compatible firemage-guest at {helper} for IPv6 setup\\n' >&2; exit 1; fi\n{helper} --network-setup /firemage/input/firemage/network.json\n"
            ),
            Some(serde_json::to_string(&setup)?),
        )
    } else {
        let address = attachment.address.context("missing IPv4 guest")?;
        let subnet = network.subnet.context("missing IPv4 subnet")?.trunc();
        let gateway = network.gateway.context("missing IPv4 gateway")?;
        let script = format!(
            "set -eu\nip link set eth0 up\nip addr flush dev eth0\nip addr add {address}/{} dev eth0\nip route replace {gateway}/32 dev eth0\nip route replace {subnet} via {gateway} dev eth0\nip route replace default via {gateway} dev eth0\n",
            subnet.prefix_len()
        );
        let hosts = format!(
            "awk '$0 !~ /# firemage gateway$/ {{ print }}' /etc/hosts > /run/firemage-hosts\nprintf '%s\\n' '{primary} gateway.firemage.internal # firemage gateway' >> /run/firemage-hosts\ncat /run/firemage-hosts > /etc/hosts\nrm /run/firemage-hosts\n"
        );
        (script + &hosts, None)
    };
    let mut files = vec![file("firemage/network.sh", script)];
    if let Some(setup) = setup {
        files.push(file("firemage/network.json", setup));
    }
    Ok(files)
}
fn file(path: &str, content: String) -> BootFile {
    BootFile {
        path: path.into(),
        content,
        encoding: FileEncoding::Utf8,
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    }
}

#[cfg(test)]
mod tests;
