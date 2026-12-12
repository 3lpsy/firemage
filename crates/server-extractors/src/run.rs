/// Optional `run` query parameter of the log and file routes, validated before any lookup.
pub fn run_param(run: &Option<String>) -> anyhow::Result<Option<&str>> {
    if let Some(run) = run {
        firemage_wire::ensure_asset_id(run)?;
    }
    Ok(run.as_deref())
}
