#[derive(clap::Parser)]
pub struct Options {
    #[command(subcommand)]
    pub command: Root,
}

#[derive(clap::Subcommand)]
pub enum Root {
    #[command(subcommand)]
    Vm(crate::Command),
}
