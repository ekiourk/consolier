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

    fn has_plugin(&self, name: &str) -> bool {
        PluginManager::find_binary(name).is_some()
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
        // The first call starts the plugin, which can take a while.
        let handle = tokio::select! {
            handle = self.manager.get(&call.plugin) => {
                handle.map_err(|e| ConnectorError::Failed(e.to_string()))?
            }
            _ = ctx.cancel.cancelled() => return Err(ConnectorError::Cancelled),
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::PluginHandle;
    use consolier_core::Redactor;
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::{Duration, Instant};

    #[derive(Clone, Default)]
    struct SharedBuf(Arc<StdMutex<Vec<u8>>>);

    impl SharedBuf {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    impl std::io::Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// /bin/sh fake plugin: logs the raw execute request line to stderr.
    fn fake_plugin(dir: &std::path::Path) -> std::path::PathBuf {
        let script = r##"#!/bin/sh
printf '%s\n' '{"protocol":"consolier-plugin","protocol_version":1,"features":[]}'
IFS= read -r _hello
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"execute"'*)
      printf 'REQ %s\n' "$line" >&2
      printf '{"id":%s,"result":{"success":true}}\n' "$id"
      ;;
    *'"method":"describe"'*)
      printf '{"id":%s,"result":{"name":"peek","version":"0.1.0","protocol_version":1,"connectors":[{"name":"peek","ops":["say"]}],"permissions":{"network":[],"fs":[],"exec":false,"connectors":[]}}}\n' "$id"
      ;;
    *'"method":"shutdown"'*)
      exit 0
      ;;
  esac
done
"##;
        let path = dir.join("consolier-plugin-peek");
        crate::test_support::write_executable(&path, script);
        path
    }

    #[tokio::test]
    async fn router_teaches_plugin_the_call_redactor_before_execute() {
        // Deleting the add_redactor call in `execute` must fail this test.
        let logs = SharedBuf::default();
        let writer_logs = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .with_writer(move || writer_logs.clone())
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);

        let dir = std::env::temp_dir().join(format!(
            "consolier-plugin-router-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let binary = fake_plugin(&dir);

        let handle = PluginHandle::spawn("peek", &binary, Redactor::default())
            .await
            .expect("spawn");
        let manager = Arc::new(PluginManager::new(Redactor::default()));
        manager
            .insert_live("peek".to_string(), Arc::new(handle))
            .await;
        let router = PluginRouter::new(manager, ["peek".to_string()]);
        let secret = "quo\"te-secret99";
        let ctx = CallCtx {
            cancel: tokio_util::sync::CancellationToken::new(),
            timeout: None,
            emit: None,
            connections: Default::default(),
            redact: Redactor::new(vec![secret.to_string()]),
        };
        let out = router
            .execute(
                serde_json::json!({"plugin": "peek", "op": "say", "request": {"token": secret}}),
                &ctx,
            )
            .await
            .expect("router execute");
        assert_eq!(out["success"], true);

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if logs.text().contains("•••") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let text = logs.text();
        assert!(
            text.contains("REQ") && text.contains("•••"),
            "expected a redacted REQ log line: {text:?}"
        );
        assert!(
            !text.contains(secret) && !text.contains(r#"quo\"te-secret99"#),
            "plugin stderr leaked the secret (raw or JSON-escaped): {text:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cancelling_while_a_plugin_starts_returns_at_once() {
        // Holding the manager's lock stands in for a plugin that is still
        // starting: `get` waits on both the same way.
        let manager = Arc::new(PluginManager::new(Redactor::default()));
        let _starting = manager.lock_live().await;
        let router = PluginRouter::new(manager.clone(), ["peek".to_string()]);
        let ctx = CallCtx {
            cancel: tokio_util::sync::CancellationToken::new(),
            timeout: None,
            emit: None,
            connections: Default::default(),
            redact: Redactor::default(),
        };
        ctx.cancel.cancel();
        let call = router.execute(serde_json::json!({"plugin": "peek", "op": "say"}), &ctx);
        let result = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("cancelling did not interrupt the start");
        assert!(matches!(result, Err(ConnectorError::Cancelled)));
    }
}
