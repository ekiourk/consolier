use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::PluginCall;
use serde_json::Value;

use crate::manager::PluginManager;
use crate::proto::ExecuteParams;

/// The engine-side `plugin` connector: routes `plugin:` calls to live plugins.
pub struct PluginRouter {
    manager: Arc<PluginManager>,
    approved: HashSet<String>,
}

impl PluginRouter {
    pub fn new(manager: Arc<PluginManager>, approved: impl IntoIterator<Item = String>) -> Self {
        PluginRouter {
            manager,
            approved: approved.into_iter().collect(),
        }
    }
}

#[async_trait]
impl Connector for PluginRouter {
    fn kind(&self) -> &'static str {
        "plugin"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: PluginCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        if !self.approved.contains(&call.plugin) {
            return Err(ConnectorError::Failed(format!(
                "plugin {:?} is not approved on this machine; review and approve it with \
                 `consolier plugin approve {}`",
                call.plugin, call.plugin
            )));
        }
        let handle = self
            .manager
            .get(&call.plugin)
            .await
            .map_err(|e| ConnectorError::Failed(e.to_string()))?;
        // The plugin receives this run's params directly, so its stderr
        // (where it may log them) must be redacted with the run's full
        // redactor — including secret-typed params the spawn-time
        // redactor never knew about.
        handle.add_redactor(ctx.redact.clone());
        let params = ExecuteParams {
            connector: call.connector.clone(),
            op: call.op.clone(),
            request: call.request.clone(),
        };
        let result = handle
            .execute(params, |line| ctx.emit_line(line), Some(&ctx.cancel))
            .await;
        match result {
            Ok(v) => Ok(v),
            Err(e) if ctx.cancel.is_cancelled() => {
                let _ = e;
                Err(ConnectorError::Cancelled)
            }
            Err(e) => Ok(serde_json::json!({"success": false, "error": e.to_string()})),
        }
    }
}
