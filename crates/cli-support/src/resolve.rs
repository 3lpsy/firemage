//! Resource references on the command line: an id, or the name or alias people actually
//! know. Ambiguity is an error rather than a guess.
use crate::backend::Backend;
use firemage_wire::ensure_asset_id;

fn is_id(reference: &str) -> bool {
    ensure_asset_id(reference).is_ok()
}

fn one<T>(what: &str, reference: &str, matches: Vec<T>) -> anyhow::Result<T> {
    let count = matches.len();
    let mut matches = matches.into_iter();
    match (matches.next(), count) {
        (Some(found), 1) => Ok(found),
        (None, _) => anyhow::bail!("{what} {reference:?} not found"),
        (Some(_), n) => anyhow::bail!("{what} {reference:?} is ambiguous: {n} share it"),
    }
}

/// A VM by id or by its unique name.
pub async fn vm(backend: &Backend, reference: &str) -> anyhow::Result<String> {
    if is_id(reference) {
        return Ok(reference.to_owned());
    }
    let matches: Vec<_> = backend
        .vms()
        .await?
        .into_iter()
        .filter(|vm| vm.spec.name == reference)
        .map(|vm| vm.id)
        .collect();
    one("VM", reference, matches)
}

/// A run of a Job by id, number, `latest` or `first`; `None` stays the verb's default.
pub async fn run(
    backend: &Backend,
    vm: &str,
    reference: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let Some(reference) = reference else {
        return Ok(None);
    };
    if is_id(reference) {
        return Ok(Some(reference.to_owned()));
    }
    let runs = backend.runs(vm).await?.runs;
    let found = match reference {
        "latest" => runs.first(),
        "first" => runs.last(),
        number => {
            let number: u32 = number.parse().map_err(|_| {
                anyhow::anyhow!("run {reference:?} is not an id, number, latest or first")
            })?;
            runs.iter().find(|run| run.number == number)
        }
    };
    found
        .map(|run| run.id.clone())
        .ok_or_else(|| anyhow::anyhow!("run {reference:?} not found"))
        .map(Some)
}

pub async fn policy(backend: &Backend, reference: &str) -> anyhow::Result<String> {
    if is_id(reference) {
        return Ok(reference.to_owned());
    }
    let matches: Vec<_> = backend
        .catalog_policies()
        .await?
        .into_iter()
        .filter(|p| p.input.alias == reference)
        .map(|p| p.id)
        .collect();
    one("egress policy", reference, matches)
}

pub async fn proxy(backend: &Backend, reference: &str) -> anyhow::Result<String> {
    if is_id(reference) {
        return Ok(reference.to_owned());
    }
    let matches: Vec<_> = backend
        .catalog_proxies()
        .await?
        .into_iter()
        .filter(|p| p.input.alias == reference)
        .map(|p| p.id)
        .collect();
    one("upstream proxy", reference, matches)
}

pub async fn asset(backend: &Backend, reference: &str) -> anyhow::Result<String> {
    if is_id(reference) {
        return Ok(reference.to_owned());
    }
    let matches: Vec<_> = backend
        .file_assets()
        .await?
        .into_iter()
        .filter(|a| a.alias == reference)
        .map(|a| a.id)
        .collect();
    one("asset", reference, matches)
}

pub async fn snapshot(backend: &Backend, reference: &str) -> anyhow::Result<String> {
    if is_id(reference) {
        return Ok(reference.to_owned());
    }
    let matches: Vec<_> = backend
        .snapshots()
        .await?
        .into_iter()
        .filter(|s| s.alias == reference)
        .map(|s| s.id)
        .collect();
    one("snapshot", reference, matches)
}
