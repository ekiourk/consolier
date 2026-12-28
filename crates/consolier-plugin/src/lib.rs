//! The plugin contract. The CONTRACT is transport-independent (see
//! `wit/consolier.wit`); this crate carries the JSON wire types, the stdio
//! host, the plugin manager, and the engine-side router. A future WASM host
//! implements the same contract with no spec or protocol changes.

mod host;
mod manager;
pub mod proto;
mod router;
#[cfg(test)]
mod test_support;

pub use consolier_core::Redactor;
pub use host::{HostError, PluginHandle};
pub use manager::{PluginManager, approve_plugin, approved_plugins, plugin_data_dir};
pub use router::PluginRouter;
