use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "consolier",
    version,
    about = "A declarative operations console for the terminal"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check a deck: spec schema, references, jq and template expressions.
    Validate {
        /// Deck directory (contains deck.yaml).
        #[arg(long, default_value = ".")]
        deck: PathBuf,
        /// Profile to resolve against.
        #[arg(long)]
        profile: Option<String>,
    },
    /// Emit the deck/section JSON Schemas (for editor completion and CI).
    Schema {
        /// Write into this directory instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    match Cli::parse().cmd {
        Cmd::Validate { deck, profile } => {
            let outcome = consolier::validate_deck(&deck, profile.as_deref())?;
            for d in &outcome.diagnostics {
                eprintln!("{d}");
            }
            let errors = outcome.errors().count();
            let deck = &outcome.deck;
            let views: usize = deck.sections.iter().map(|s| s.section.views.len()).sum();
            let procs: usize = deck
                .sections
                .iter()
                .map(|s| s.section.procedures.len())
                .sum();
            println!(
                "{}: {} section(s), {views} view(s), {procs} procedure(s) — {}",
                deck.meta.name,
                deck.sections.len(),
                if errors == 0 {
                    "OK".to_string()
                } else {
                    format!("{errors} error(s)")
                }
            );
            Ok(if errors == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Cmd::Schema { out } => {
            let written = consolier::write_schemas(out.as_deref())?;
            for name in written {
                eprintln!("wrote {name}");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
