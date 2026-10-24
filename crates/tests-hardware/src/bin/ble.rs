use btleplug::api::BDAddr;
use clap::{Parser, Subcommand};
use firemage_tests_hardware::probe;
use std::time::Duration;

#[derive(Parser)]
#[command(version, about = "Pinned btleplug Hardware acceptance client")]
struct Args {
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=120))]
    timeout: u64,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    Catalog {
        #[arg(long)]
        address: BDAddr,
    },
    Forbidden {
        #[arg(long)]
        address: BDAddr,
        #[arg(long)]
        foreign_device: String,
        #[arg(long)]
        foreign_characteristic: String,
    },
    GattDenied {
        #[arg(long)]
        address: BDAddr,
    },
    ListenValues {
        #[arg(long)]
        address: BDAddr,
        #[arg(long, default_value_t=5000, value_parser=clap::value_parser!(u64).range(1..=60_000))]
        milliseconds: u64,
    },
    Scan {
        #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..=10_000))]
        milliseconds: u64,
        #[arg(long, value_delimiter = ',')]
        expect: Vec<BDAddr>,
    },
    Exercise {
        #[arg(long)]
        address: BDAddr,
        #[arg(long)]
        expect_read: Option<String>,
        #[arg(long, default_value = "314159")]
        write: String,
    },
    Read {
        #[arg(long)]
        address: BDAddr,
    },
    Subscribe {
        #[arg(long)]
        address: BDAddr,
        #[arg(long, default_value_t = 5000, value_parser = clap::value_parser!(u64).range(1..=60_000))]
        milliseconds: u64,
    },
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    // libdbus may block synchronous setup or runtime teardown. Allow one second
    // beyond the cooperative deadline for cancellation before forcing process exit.
    std::thread::Builder::new()
        .name("client-deadline".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(args.timeout + 1));
            eprintln!(
                "Bluetooth client deadline exceeded after {} seconds",
                args.timeout
            );
            std::process::exit(124);
        })?;
    let result = tokio::time::timeout(Duration::from_secs(args.timeout), async {
        match args.command {
            Command::Catalog { address } => {
                firemage_tests_hardware::hostile::catalog(&address.to_string()).await
            }
            Command::Forbidden {
                address,
                foreign_device,
                foreign_characteristic,
            } => {
                firemage_tests_hardware::hostile::forbidden(
                    &address.to_string(),
                    &foreign_device,
                    &foreign_characteristic,
                )
                .await
            }
            Command::GattDenied { address } => {
                firemage_tests_hardware::hostile::gatt_denied(&address.to_string()).await
            }
            Command::ListenValues {
                address,
                milliseconds,
            } => firemage_tests_hardware::listen::values(&address.to_string(), milliseconds).await,
            Command::Scan {
                milliseconds,
                expect,
            } => probe::scan(milliseconds, expect).await,
            Command::Exercise {
                address,
                expect_read,
                write,
            } => {
                probe::exercise(
                    address,
                    expect_read.map(|value| probe::bytes(&value)).transpose()?,
                    probe::bytes(&write)?,
                )
                .await
            }
            Command::Read { address } => probe::read(address).await,
            Command::Subscribe {
                address,
                milliseconds,
            } => probe::subscribe(address, milliseconds).await,
        }
    })
    .await??;
    println!("{result}");
    Ok(())
}
