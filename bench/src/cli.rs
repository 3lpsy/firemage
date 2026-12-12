use crate::aggregate::{Scope, aggregate};
use crate::matrix::{Mode, Revision, SHARDS, Selection};
use crate::runner::{RunArgs, run};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// The dispatch-only Firemage sync-engine benchmark.
#[derive(Parser)]
#[command(name = "firemage-bench", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs one shard (or one case of it) on a disposable host; changes host resources as root.
    Run {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        results: PathBuf,
        #[arg(long, default_value = "/opt/firemage/fixtures")]
        fixtures: PathBuf,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(SHARDS))]
        shard: String,
        #[arg(long, default_value = "")]
        case: String,
        #[arg(long, value_enum, default_value = "acceptance")]
        mode: Mode,
        #[arg(long, value_enum, default_value = "candidate")]
        revision: Revision,
        /// Required: authorizes namespaces, mounts, identities and guests on this host.
        #[arg(long)]
        confirm: bool,
        #[arg(long, hide = true)]
        parent_netns: Option<String>,
        #[arg(long, hide = true)]
        guest_host: Option<PathBuf>,
    },
    /// The real-guest suite on a prepared host; `run --shard guests` starts it.
    #[command(hide = true)]
    Guests {
        #[arg(long)]
        host: PathBuf,
        #[arg(long)]
        results: PathBuf,
        /// Required, as for `run`: the suite starts a server and real guests as root.
        #[arg(long)]
        confirm: bool,
    },
    /// Verifies shard reports against their bundle manifest and writes one bounded index.
    Aggregate {
        #[arg(long)]
        manifest: PathBuf,
        /// `all`, or the one shard the reports cover.
        #[arg(long, default_value = "all")]
        selection: String,
        #[arg(long, default_value = "")]
        case: String,
        #[arg(long, value_enum, default_value = "acceptance")]
        mode: Mode,
        #[arg(long, value_enum, default_value = "candidate")]
        revision: Revision,
        #[arg(long)]
        output: PathBuf,
        reports: Vec<PathBuf>,
    },
    /// Writes `benchmark.json` for a built bundle directory.
    Manifest {
        #[arg(long)]
        bundle: PathBuf,
        /// The candidate's full commit SHA.
        #[arg(long)]
        source: String,
        /// The compiler that built the bundle, as `rustc --version` prints it.
        #[arg(long)]
        rustc: String,
        /// The build image reference.
        #[arg(long)]
        image: String,
    },
    /// Overlays the candidate's probe onto the pristine baseline worktree before its build.
    Baseline {
        #[arg(long)]
        source: PathBuf,
        #[arg(long)]
        baseline: PathBuf,
    },
}

fn report(outcome: crate::error::Outcome<()>) -> i32 {
    match outcome {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("firemage-bench: {error}");
            1
        }
    }
}

pub fn main() -> i32 {
    match Cli::parse().command {
        Command::Run {
            bundle,
            results,
            fixtures,
            shard,
            case,
            mode,
            revision,
            confirm,
            parent_netns,
            guest_host,
        } => {
            if !confirm {
                eprintln!(
                    "firemage-bench: --confirm is required for disposable-host resource changes"
                );
                return 2;
            }
            let prepared = std::fs::create_dir_all(&results).and_then(|()| {
                Ok((
                    std::fs::canonicalize(&bundle)?,
                    std::fs::canonicalize(&results)?,
                ))
            });
            let prepared = prepared.and_then(|paths| Ok((paths, std::path::absolute(&fixtures)?)));
            let Ok(((bundle, results), fixtures)) = prepared else {
                eprintln!("firemage-bench: the bundle and results directories must exist");
                return 2;
            };
            let selection = Selection {
                shard,
                case,
                mode,
                revision,
            };
            run(RunArgs {
                bundle,
                results,
                fixtures,
                selection,
                parent_netns,
                guest_host,
            })
        }
        Command::Guests {
            host,
            results,
            confirm,
        } => {
            if !confirm || !crate::control::is_root() {
                eprintln!("firemage-bench: the guest suite requires --confirm and root");
                return 2;
            }
            crate::guests::run_guests(&host, &results)
        }
        Command::Aggregate {
            manifest,
            selection,
            case,
            mode,
            revision,
            output,
            reports,
        } => {
            let scope = Scope {
                selection,
                case,
                mode,
                revision,
            };
            match aggregate(&manifest, &scope, &reports, &output) {
                Ok(true) => 0,
                Ok(false) => {
                    eprintln!(
                        "firemage-bench: selected benchmark scope failed: required reports, coverage or cleanup evidence are missing"
                    );
                    1
                }
                Err(error) => report(Err(error)),
            }
        }
        Command::Manifest {
            bundle,
            source,
            rustc,
            image,
        } => report(crate::bundle::write_manifest(&bundle, &source, (&rustc, &image)).map(|_| ())),
        Command::Baseline { source, baseline } => {
            report(crate::baseline::prepare(&source, &baseline))
        }
    }
}
