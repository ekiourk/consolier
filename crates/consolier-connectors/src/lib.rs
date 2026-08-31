//! Built-in connectors. Each is a cargo feature; a `minimal` build of the
//! binary carries only exec + net, and the linux-host deck must work there.

#[cfg(feature = "exec")]
mod exec;
#[cfg(feature = "net")]
mod net;

use consolier_core::Registry;

/// A registry with every connector this build carries.
pub fn builtin_registry() -> Registry {
    #[allow(unused_mut)]
    let mut registry = Registry::default();
    #[cfg(feature = "exec")]
    registry.register(std::sync::Arc::new(exec::ExecConnector));
    #[cfg(feature = "net")]
    registry.register(std::sync::Arc::new(net::NetConnector));
    registry
}
