//! The consolier engine: executes procedures and view snapshots against a
//! connector registry, produces verdicts and reports. No terminal code here —
//! the TUI and the headless CLI drive the same API.

mod connector;
mod report;
mod runner;
mod secrets;
mod view;

pub use connector::{CallCtx, Connector, ConnectorError, Registry};
pub use report::{Report, StepReport, exit_code, to_markdown};
pub use runner::{RunEvent, RunOptions, Verdict, run_procedure};
pub use secrets::{Redactor, resolve_refs};
pub use view::snapshot_view;
