//! The consolier engine: executes procedures and view snapshots against a
//! connector registry, produces verdicts and reports. No terminal code here —
//! the TUI and the headless CLI drive the same API.

mod connector;
pub mod obs;
mod process;
mod report;
mod requires;
mod runner;
mod secrets;
mod section;
mod view;

pub use connector::{CallCtx, Connector, ConnectorError, Registry};
pub use process::ProcessTree;
pub use report::{
    Report, StepReport, exit_code, save_history, section_to_markdown, to_junit, to_markdown,
};
pub use requires::missing_requirements;
pub use runner::{RunEvent, RunOptions, Verdict, run_procedure, unmet};
pub use secrets::{Redactor, resolve_refs};
pub use section::{SectionEvent, SectionOptions, SectionReport, run_section};
pub use view::{fetch_choices, snapshot_view, snapshot_view_raw};
