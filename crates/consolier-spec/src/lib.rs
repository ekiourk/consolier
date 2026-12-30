//! The consolier deck spec: data model, loader, structural validation, JSON Schema.
//!
//! A *deck* is a directory: `deck.yaml` plus section files matched by its `includes`
//! globs. This crate knows nothing about execution; expression checking (jq/templates)
//! lives in `consolier-expr`, execution in `consolier-core`.

mod duration;
mod load;
mod model;
mod validate;

pub use duration::{HumanDuration, Refresh};
pub use load::{Deck, LoadError, LoadedSection, deck_from_files, load_deck, resolve_profile};
pub use model::*;
pub use validate::{
    Diagnostic, OUTPUT_WIDGETS, Severity, unreachable_action, validate, widget_from_exprs,
};

/// JSON Schema for `deck.yaml`.
pub fn deck_schema() -> schemars::Schema {
    schemars::schema_for!(model::DeckFile)
}

/// JSON Schema for a section file.
pub fn section_schema() -> schemars::Schema {
    schemars::schema_for!(model::Section)
}
