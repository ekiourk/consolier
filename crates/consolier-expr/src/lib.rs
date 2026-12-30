//! The two expression languages of a deck — and only these two:
//! jq (via jaq) for transforms/assertions/bindings, minijinja for string templating.

mod check;
mod jq;
mod template;

pub use check::check_deck;
pub use jq::{Jq, jq_check, jq_eval};
pub use template::{template_check, template_render};

/// Compile-check a widget/output `from` binding: `name [| jq]`.
/// The jq half sees `$selected` (bound by the TUI to the selected row index).
pub fn from_check(expr: &str) -> Result<(), String> {
    match expr.split_once('|') {
        None => Ok(()),
        Some((_, tail)) => jq_check(&format!("0 as $selected | ({tail})")),
    }
}
