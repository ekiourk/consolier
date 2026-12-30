//! Library surface of the `consolier` binary, kept thin so integration tests
//! (and later the TUI) can drive the same code paths as the CLI.

pub mod templates;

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
    Ok(check_deck(deck, profile))
}

/// Every check on a deck that is already loaded.
pub fn check_deck(deck: Deck, profile: Option<&str>) -> ValidateOutcome {
    let mut diagnostics = consolier_spec::validate(&deck);
    diagnostics.extend(consolier_expr::check_deck(&deck));

    if let Err(message) = consolier_spec::resolve_profile(&deck, profile) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            context: "deck.yaml: profiles".into(),
            message,
        });
    }

    ValidateOutcome { deck, diagnostics }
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

// ------------------------------------------------------------------ running

use consolier_spec::{Param, ParamType, Procedure, View};
use serde_json::Value;

/// Find a procedure by deck-global name.
pub fn find_procedure<'d>(deck: &'d Deck, name: &str) -> Option<&'d Procedure> {
    deck.sections
        .iter()
        .flat_map(|s| &s.section.procedures)
        .find(|p| p.name == name)
}

/// Find a view by name (optionally qualified as `Section/name`).
pub fn find_view<'d>(deck: &'d Deck, name: &str) -> Option<&'d View> {
    deck.sections
        .iter()
        .flat_map(|s| &s.section.views)
        .find(|v| v.name == name || name.ends_with(&format!("/{}", v.name)))
}

/// Parse `k=v` CLI params against the procedure's param specs: apply defaults,
/// check required/pattern, coerce types.
pub fn build_params(procedure: &Procedure, given: &[(String, String)]) -> anyhow::Result<Value> {
    let mut out = serde_json::Map::new();
    for spec in &procedure.params {
        let raw = given.iter().find(|(k, _)| *k == spec.name).map(|(_, v)| v);
        let value = match (raw, &spec.default) {
            (Some(raw), _) => coerce(spec, raw)?,
            (None, Some(default)) => default.clone(),
            (None, None) if spec.required => {
                anyhow::bail!(
                    "missing required param {:?} (--param {}=...)",
                    spec.name,
                    spec.name
                )
            }
            (None, None) => Value::Null,
        };
        out.insert(spec.name.clone(), value);
    }
    for (k, _) in given {
        if !procedure.params.iter().any(|p| p.name == *k) {
            anyhow::bail!(
                "unknown param {k:?} (procedure {} takes {:?})",
                procedure.name,
                procedure.params.iter().map(|p| &p.name).collect::<Vec<_>>()
            );
        }
    }
    Ok(Value::Object(out))
}

fn coerce(spec: &Param, raw: &str) -> anyhow::Result<Value> {
    let v = match spec.kind {
        ParamType::String | ParamType::Secret | ParamType::Path | ParamType::Duration => {
            spec.check_pattern(raw).map_err(|e| anyhow::anyhow!(e))?;
            Value::String(raw.to_string())
        }
        ParamType::Int => Value::from(raw.parse::<i64>()?),
        ParamType::Float => Value::from(raw.parse::<f64>()?),
        ParamType::Bool => Value::from(raw.parse::<bool>()?),
        ParamType::Choice => {
            check_choice(spec, raw)?;
            Value::String(raw.to_string())
        }
        ParamType::Multichoice => {
            let items: Vec<&str> = raw.split(',').map(str::trim).collect();
            for i in &items {
                check_choice(spec, i)?;
                spec.check_pattern(i).map_err(|e| anyhow::anyhow!(e))?;
            }
            Value::from(items)
        }
    };
    Ok(v)
}

fn check_choice(spec: &Param, value: &str) -> anyhow::Result<()> {
    if !spec.choices.is_empty() && !spec.choices.iter().any(|c| c == value) {
        anyhow::bail!(
            "param {:?}: {value:?} is not one of {:?}",
            spec.name,
            spec.choices
        );
    }
    Ok(())
}

/// Connection file paths (`descriptor_set`, `ca_bundle`) resolve relative to
/// the deck directory, so a deck is copyable as a unit.
fn absolutize_connection_paths(deck: &mut Deck) {
    let root = deck.root.clone();
    for conn in deck.meta.connections.values_mut() {
        use consolier_spec::Connection;
        let fix = |p: &mut Option<String>| {
            if let Some(path) = p
                && !std::path::Path::new(path).is_absolute()
            {
                *path = root.join(&*path).display().to_string();
            }
        };
        match conn {
            Connection::Grpc { descriptor_set, .. } => fix(descriptor_set),
            Connection::Http { ca_bundle, .. } => fix(ca_bundle),
            _ => {}
        }
    }
}

/// Resolve `${env:}` / `${file:}` / `${cmd:}` refs in the connections, then
/// make their file paths absolute. Returns the secret values for redaction.
pub fn resolve_connections(deck: &mut Deck) -> anyhow::Result<Vec<String>> {
    let mut conns = serde_json::to_value(&deck.meta.connections)?;
    let secrets = consolier_core::resolve_refs(&mut conns).map_err(|e| anyhow::anyhow!(e))?;
    deck.meta.connections = serde_json::from_value(conns)?;
    // Only now: a path may come from a ref, and that one may be absolute.
    absolutize_connection_paths(deck);
    Ok(secrets)
}
