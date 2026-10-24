use clap::Parser;

#[derive(Parser)]
#[command(
    version,
    about = "Run infrastructure acceptance tests against a built Firemage binary"
)]
struct Cli {
    #[command(flatten)]
    options: firemage_tests_infra::Options,
}

fn main() -> anyhow::Result<()> {
    firemage_tests_infra::run(Cli::parse().options)
}
