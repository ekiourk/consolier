//! Library surface of the `consolier` binary, kept thin so integration tests
//! (and later the TUI) can drive the same code paths as the CLI.

use std::path::Path;

use anyhow::Context;
use consolier_spec::{Deck, Diagnostic, Severity};

#[derive(Debug)]
pub struct ValidateOutcome {
    pub deck: Deck,
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidateOutcome {
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
    }
}

/// Load a deck and run every check: structural, referential, expressions.
pub fn validate_deck(dir: &Path, profile: Option<&str>) -> anyhow::Result<ValidateOutcome> {
    let deck = consolier_spec::load_deck(dir)
        .with_context(|| format!("loading deck from {}", dir.display()))?;

    let mut diagnostics = consolier_spec::validate(&deck);
    diagnostics.extend(consolier_expr::check_deck(&deck));

    if let Err(message) = consolier_spec::resolve_profile(&deck, profile) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            context: "deck.yaml: profiles".into(),
            message,
        });
    }

    Ok(ValidateOutcome { deck, diagnostics })
}

/// Write (or print) the spec JSON Schemas. Returns the file names written.
pub fn write_schemas(out: Option<&Path>) -> anyhow::Result<Vec<String>> {
    let schemas = [
        ("deck.schema.json", consolier_spec::deck_schema()),
        ("section.schema.json", consolier_spec::section_schema()),
    ];
    let mut written = Vec::new();
    for (name, schema) in schemas {
        let text = serde_json::to_string_pretty(&schema)? + "\n";
        match out {
            Some(dir) => {
                std::fs::create_dir_all(dir)?;
                std::fs::write(dir.join(name), text)?;
                written.push(name.to_string());
            }
            None => print!("{text}"),
        }
    }
    Ok(written)
}
