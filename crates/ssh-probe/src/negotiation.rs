use crate::{
    algorithms::*,
    wire::{Reader, string},
};
use anyhow::{Result, anyhow, ensure};
use ring::rand::{SecureRandom, SystemRandom};

pub(crate) struct Negotiated {
    pub(crate) kex: &'static str,
    pub(crate) host: &'static str,
    pub(crate) cipher_in: &'static str,
    pub(crate) mac_in: &'static str,
    pub(crate) strict: bool,
    pub(crate) skip_guess: bool,
}

pub(crate) fn proposal(certificates: bool) -> Result<Vec<u8>> {
    let mut out = vec![20; 17];
    SystemRandom::new()
        .fill(&mut out[1..])
        .map_err(|_| anyhow!("SSH random source failed"))?;
    let mut kex = KEX.join(",");
    kex.push_str(",ext-info-c,kex-strict-c-v00@openssh.com");
    string(&mut out, kex.as_bytes());
    let hosts = host_preferences(certificates).join(",");
    string(&mut out, hosts.as_bytes());
    for names in [CIPHER, CIPHER, MAC, MAC, &["none"], &["none"], &[], &[]] {
        string(&mut out, names.join(",").as_bytes());
    }
    out.extend_from_slice(&[0; 5]);
    Ok(out)
}
fn host_preferences(certificates: bool) -> Vec<&'static str> {
    if certificates {
        CERT.iter().chain(HOST).copied().collect()
    } else {
        HOST.to_vec()
    }
}
fn names<'a>(reader: &mut Reader<'a>) -> Result<Vec<&'a str>> {
    let raw = reader.string()?;
    ensure!(raw.len() <= 16384, "SSH algorithm list exceeds limit");
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let text = std::str::from_utf8(raw)?;
    let names: Vec<_> = text.split(',').collect();
    ensure!(names.len() <= 256, "SSH algorithm count exceeds limit");
    ensure!(
        names
            .iter()
            .all(|n| !n.is_empty() && n.len() <= 256 && n.bytes().all(|b| (33..=126).contains(&b))),
        "invalid SSH algorithm name"
    );
    Ok(names)
}
fn select(local: &[&'static str], remote: &[&str]) -> Result<&'static str> {
    local
        .iter()
        .find(|name| remote.contains(name))
        .copied()
        .ok_or_else(|| anyhow!("no supported SSH algorithm in server proposal"))
}
pub(crate) fn negotiate(packet: &[u8], certificates: bool) -> Result<Negotiated> {
    let mut reader = Reader(packet);
    ensure!(reader.byte()? == 20, "expected SSH key exchange proposal");
    reader.take(16)?;
    let kex = names(&mut reader)?;
    let host = names(&mut reader)?;
    let c_out = names(&mut reader)?;
    let c_in = names(&mut reader)?;
    let m_out = names(&mut reader)?;
    let m_in = names(&mut reader)?;
    for _ in 0..2 {
        ensure!(
            names(&mut reader)?.contains(&"none"),
            "SSH server requires compression"
        );
    }
    for _ in 0..2 {
        names(&mut reader)?;
    }
    let follows = reader.byte()? != 0;
    ensure!(
        reader.uint()? == 0,
        "invalid SSH key exchange reserved field"
    );
    reader.end()?;
    let selected_kex = select(KEX, &kex)?;
    let selected_host = select(&host_preferences(certificates), &host)?;
    let cipher_out = select(CIPHER, &c_out)?;
    let cipher_in = select(CIPHER, &c_in)?;
    if cipher_out.ends_with("-ctr") {
        select(MAC, &m_out)?;
    }
    let mac_in = if cipher_in.ends_with("-ctr") {
        select(MAC, &m_in)?
    } else {
        MAC[0]
    };
    Ok(Negotiated {
        kex: selected_kex,
        host: selected_host,
        cipher_in,
        mac_in,
        strict: kex.contains(&"kex-strict-s-v00@openssh.com"),
        skip_guess: follows
            && (kex.first().copied() != Some(selected_kex)
                || host.first().copied() != Some(selected_host)),
    })
}
