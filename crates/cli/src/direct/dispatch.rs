use crate::args::{Direct, DirectCommand};

/// `firemage direct -d DIR <command>`: every verb opens the data directory in-process.
pub async fn run(direct: Direct) -> anyhow::Result<()> {
    let flags = direct.server.into_settings();
    match direct.command {
        DirectCommand::Init { force } => super::init(flags, force).await,
        DirectCommand::Dispose { yes, force } => super::dispose::dispose(flags, yes, force).await,
        DirectCommand::Doctor(output) => {
            let source = firemage_doctor::Source::Direct {
                flags: Box::new(flags),
            };
            crate::doctor::run(source, output).await
        }
        DirectCommand::Apply {
            manifest,
            no_run,
            from,
            quiet,
            rebuild,
        } => {
            let backend = super::open::open(flags).await?;
            let options = super::apply::Options {
                no_run,
                from,
                quiet,
                rebuild,
            };
            super::apply::apply(&backend, &manifest, options).await
        }
        DirectCommand::Resource(resource) => {
            let backend = super::open::open(flags).await?;
            super::check::warn(&backend);
            crate::run_resource(resource, &backend).await
        }
    }
}
