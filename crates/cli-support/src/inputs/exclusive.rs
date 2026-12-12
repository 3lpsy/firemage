/// A document path and field flags are alternatives; naming both is a mistake.
pub(super) fn ensure_exclusive(file: bool, fields: bool, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !(file && fields),
        "{what}: give --file or the field flags, not both"
    );
    anyhow::ensure!(file || fields, "{what}: give --file or the field flags");
    Ok(())
}
