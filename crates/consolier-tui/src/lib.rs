//! The consolier TUI. All data comes from the engine (`consolier-core`); this
//! crate only renders and routes input.

mod app;
mod data;
mod links;
mod screens;
mod show;
mod theme;

pub use app::run_tui;
