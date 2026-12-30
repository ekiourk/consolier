use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use consolier_spec::Connection;
use indexmap::IndexMap;
use tokio_util::sync::CancellationToken;

/// Everything a connector may need besides its own payload.
pub struct CallCtx {
    pub cancel: CancellationToken,
    pub timeout: Option<Duration>,
    /// Live raw output (lines) for the run pane; connectors also return the
    /// full result value at the end.
    pub emit: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    pub connections: IndexMap<String, Connection>,
    /// Redactor for this call, including any secret-typed params of the
    /// running procedure. Connectors that surface raw output anywhere
    /// (notably plugin stderr) must apply it.
    pub redact: crate::secrets::Redactor,
}

impl CallCtx {
    pub fn emit_line(&self, line: impl Into<String>) {
        if let Some(tx) = &self.emit {
            let _ = tx.send(line.into());
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectorError {
    /// The call could not run at all (bad payload, missing binary, ...).
    #[error("{0}")]
    Failed(String),
    #[error("cancelled")]
    Cancelled,
    #[error("timed out")]
    Timeout,
}

/// One connector (built-in or plugin-backed). The payload is the rendered call
/// as JSON; the connector deserializes its own typed call from it. The result
/// value should carry `success: bool` — the runner fails the step when false.
#[async_trait::async_trait]
pub trait Connector: Send + Sync {
    fn kind(&self) -> &'static str;
    /// Whether the `plugin` connector can find this plugin.
    fn has_plugin(&self, _name: &str) -> bool {
        false
    }
    async fn execute(
        &self,
        payload: serde_json::Value,
        ctx: &CallCtx,
    ) -> Result<serde_json::Value, ConnectorError>;
}

#[derive(Default, Clone)]
pub struct Registry {
    map: HashMap<&'static str, Arc<dyn Connector>>,
}

impl Registry {
    pub fn register(&mut self, connector: Arc<dyn Connector>) {
        self.map.insert(connector.kind(), connector);
    }
    pub fn get(&self, kind: &str) -> Option<Arc<dyn Connector>> {
        self.map.get(kind).cloned()
    }
    pub fn kinds(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self.map.keys().copied().collect();
        v.sort_unstable();
        v
    }
}
