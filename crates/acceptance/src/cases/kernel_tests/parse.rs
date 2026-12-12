#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PasswdUser {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TestSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
}

/// Selects a real non-root passwd account with a usable login shell, preferring `sudo_user`.
pub(crate) fn select_non_root_user(passwd: &str, sudo_user: Option<&str>) -> Option<PasswdUser> {
    let users: Vec<PasswdUser> = passwd.lines().filter_map(parse_passwd_user).collect();
    sudo_user
        .and_then(|name| users.iter().find(|u| u.name == name))
        .or_else(|| users.iter().find(|u| u.uid >= 1000))
        .or_else(|| users.first())
        .cloned()
}

fn parse_passwd_user(line: &str) -> Option<PasswdUser> {
    let f: Vec<&str> = line.split(':').collect();
    let [name, _, uid, gid, _, _, shell] = f.as_slice() else {
        return None;
    };
    let (uid, gid): (u32, u32) = (uid.parse().ok()?, gid.parse().ok()?);
    let ok_name = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let ok_shell = !shell.is_empty()
        && !["/nologin", "/false", "/sync"]
            .iter()
            .any(|s| shell.ends_with(s));
    (uid > 0 && uid < 65534 && gid > 0 && ok_name && ok_shell).then(|| PasswdUser {
        name: (*name).to_owned(),
        uid,
        gid,
    })
}

/// Parses `test result: ok. N passed; M failed; K ignored; ...` from libtest or libtest-mimic.
pub(crate) fn parse_libtest_summary(stdout: &str) -> Option<TestSummary> {
    let tail = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with("test result:"))?
        .split_once('.')?
        .1;
    let count = |label: &str| {
        tail.split(';').find_map(|p| {
            let mut w = p.split_whitespace();
            let v: usize = w.next()?.parse().ok()?;
            (w.next()? == label).then_some(v)
        })
    };
    Some(TestSummary {
        passed: count("passed")?,
        failed: count("failed")?,
        ignored: count("ignored")?,
    })
}
