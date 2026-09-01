//! Wire types, v1: newline-delimited JSON over stdio.
//!
//! Handshake: the plugin speaks first — one `Hello` line on stdout; the host
//! answers with its own `Hello`. The host loads plugins with an OLDER or equal
//! protocol version, never newer. After the handshake the host sends
//! `Request` lines; the plugin answers with `PluginMsg` lines tagged by `id`
//! (any number of `stream` lines, then exactly one `result` or `error`).
//! `cancel` and `shutdown` are id-less notifications. stderr is for logs only.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL: &str = "consolier-plugin";
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: String,
    pub protocol_version: u32,
    #[serde(default)]
    pub features: Vec<String>,
}

impl Hello {
    pub fn ours() -> Self {
        Hello {
            protocol: PROTOCOL.into(),
            protocol_version: PROTOCOL_VERSION,
            features: vec![],
        }
    }
}

/// Host → plugin. `id` is absent for notifications (`cancel`, `shutdown`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostMsg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// Plugin → host, tagged by the request id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginMsg {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// v1 streams lines; richer typed events are a future feature flag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamEvent {
    pub line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub protocol_version: u32,
    #[serde(default)]
    pub connectors: Vec<ConnectorSpec>,
    #[serde(default)]
    pub permissions: Permissions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorSpec {
    pub name: String,
    #[serde(default)]
    pub doc: String,
    #[serde(default)]
    pub ops: Vec<String>,
    #[serde(default)]
    pub config_schema: Value,
    #[serde(default)]
    pub request_schema: Value,
}

/// Declared, not sandbox-enforced under stdio: shown at approval time and
/// recorded. The WASM host enforces them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub network: Vec<String>,
    #[serde(default)]
    pub fs: Vec<String>,
    #[serde(default)]
    pub exec: bool,
    /// Built-in connectors the plugin may call back into (reserved).
    #[serde(default)]
    pub connectors: Vec<String>,
}

impl Permissions {
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.network.is_empty() {
            parts.push(format!("network: {}", self.network.join(", ")));
        }
        if !self.fs.is_empty() {
            parts.push(format!("fs: {}", self.fs.join(", ")));
        }
        if self.exec {
            parts.push("exec: may run commands".into());
        }
        if !self.connectors.is_empty() {
            parts.push(format!("connectors: {}", self.connectors.join(", ")));
        }
        if parts.is_empty() {
            parts.push("none declared".into());
        }
        parts.join("\n")
    }
}

/// Params of the `execute` method.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecuteParams {
    #[serde(default)]
    pub connector: Option<String>,
    pub op: String,
    #[serde(default)]
    pub request: Value,
}
