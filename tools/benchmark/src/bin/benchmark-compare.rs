use clap::Parser;
use zc_benchmark::cli::{self, ArtifactCommand};

/// Validate, assemble or compare schema-4 Craftination benchmark artifacts.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: ArtifactCommand,
}

fn main() -> anyhow::Result<()> {
    cli::run(Cli::parse().command)
}
