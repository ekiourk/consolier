//! Built-in connectors. Each is a cargo feature; a `minimal` build of the
//! binary carries only exec + net, and the linux-host deck must work there.

#[cfg(feature = "exec")]
mod exec;
#[cfg(feature = "grpc")]
mod grpc;
#[cfg(feature = "http")]
mod http_conn;
#[cfg(feature = "kubernetes")]
mod k8s;
#[cfg(feature = "net")]
mod net;
#[cfg(feature = "sql")]
mod sql;

use consolier_core::Registry;

/// A registry with every connector this build carries.
pub fn builtin_registry() -> Registry {
    #[allow(unused_mut)]
    let mut registry = Registry::default();
    #[cfg(feature = "exec")]
    registry.register(std::sync::Arc::new(exec::ExecConnector));
    #[cfg(feature = "net")]
    registry.register(std::sync::Arc::new(net::NetConnector));
    #[cfg(feature = "http")]
    registry.register(std::sync::Arc::new(http_conn::HttpConnector));
    #[cfg(feature = "sql")]
    registry.register(std::sync::Arc::new(sql::SqlConnector));
    #[cfg(feature = "kubernetes")]
    registry.register(std::sync::Arc::new(k8s::KubernetesConnector));
    #[cfg(feature = "grpc")]
    registry.register(std::sync::Arc::new(grpc::GrpcConnector));
    registry
}
