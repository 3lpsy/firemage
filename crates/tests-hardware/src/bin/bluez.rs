use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Test-only BlueZ fixture on an explicit private bus")]
struct Args {
    #[arg(long)]
    bus_address: String,
    #[arg(long)]
    control: PathBuf,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    firemage_tests_hardware::bluez::run(&args.bus_address, &args.control).await
}
