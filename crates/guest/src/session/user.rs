use std::{fs::File, io, io::Read, path::Path};

const MAX_ACCOUNT_FILE_BYTES: u64 = 1024 * 1024;
const NGROUPS_MAX: usize = 65_536;

/// A guest account resolved from `/etc/passwd` and `/etc/group`; the static helper has no NSS.
#[derive(Debug, PartialEq, Eq)]
pub struct GuestUser {
    pub name: String,
    pub uid: libc::uid_t,
    pub gid: libc::gid_t,
    pub groups: Vec<libc::gid_t>,
    pub home: String,
    pub shell: String,
    /// The `tty` group, used to give the slave PTY mode 0620.
    pub tty_gid: Option<libc::gid_t>,
}

pub fn resolve_user(name: &str) -> io::Result<GuestUser> {
    let passwd = read_bounded(Path::new("/etc/passwd"))?;
    let group = match read_bounded(Path::new("/etc/group")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        result => result?,
    };
    resolve_user_from(&passwd, &group, name)
}

/// A decimal name matches by uid; a uid without a passwd entry is refused. The first matching
/// line wins, and a malformed one is refused rather than skipped for a later duplicate.
pub fn resolve_user_from(passwd: &str, group: &str, name: &str) -> io::Result<GuestUser> {
    let by_uid = name.bytes().all(|byte| byte.is_ascii_digit());
    let entry = entries(passwd, 7)
        .find(|fields| {
            if by_uid {
                fields[2].parse::<libc::uid_t>().ok() == name.parse().ok()
            } else {
                fields[0] == name
            }
        })
        .and_then(|fields| Some((fields[2].parse().ok()?, fields[3].parse().ok()?, fields)));
    let Some((uid, gid, fields)) = entry else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "unknown guest user",
        ));
    };
    let account = fields[0].to_owned();
    let mut groups = vec![gid];
    let mut tty_gid = None;
    for fields in entries(group, 4) {
        let Ok(id) = fields[2].parse::<libc::gid_t>() else {
            continue;
        };
        if fields[0] == "tty" && tty_gid.is_none() {
            tty_gid = Some(id);
        }
        if fields[3].split(',').any(|member| member == account)
            && !groups.contains(&id)
            && groups.len() < NGROUPS_MAX
        {
            groups.push(id);
        }
    }
    let home = if fields[5].is_empty() { "/" } else { fields[5] };
    Ok(GuestUser {
        name: account,
        uid,
        gid,
        groups,
        home: home.to_owned(),
        shell: login_shell(fields[6]),
        tty_gid,
    })
}

// Accounts with a nologin shell still get a usable SHELL for the requested command.
fn login_shell(shell: &str) -> String {
    if shell.is_empty() || shell.ends_with("/nologin") || shell.ends_with("/false") {
        "/bin/sh".into()
    } else {
        shell.into()
    }
}

// Skips comments, NIS `+`/`-` entries and lines without the expected field count.
fn entries(text: &str, count: usize) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with(['#', '+', '-']))
        .map(|line| line.split(':').collect::<Vec<_>>())
        .filter(move |fields| fields.len() == count && !fields[0].is_empty())
}

fn read_bounded(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(MAX_ACCOUNT_FILE_BYTES + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_ACCOUNT_FILE_BYTES {
        return Err(io::Error::other("guest account file exceeds 1 MiB"));
    }
    Ok(text)
}
