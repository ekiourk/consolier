use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::proto::{self, ExecuteParams, Hello, HostMsg, Manifest, PluginMsg};

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("cannot start plugin {name}: {source}")]
    Spawn {
        name: String,
        source: std::io::Error,
    },
    #[error("handshake with {0}: {1}")]
    Handshake(String, String),
    #[error("plugin {0} speaks protocol v{1}, this host speaks v{2} — upgrade consolier")]
    ProtocolTooNew(String, u32, u32),
    #[error("{0}")]
    Failed(String),
    #[error("plugin exited")]
    Gone,
}

/// One live plugin process.
pub struct PluginHandle {
    pub name: String,
    pub manifest: Manifest,
    stdin: Mutex<tokio::process::ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<PluginMsg>>>>,
    next_id: AtomicU64,
    /// Shared with the stderr pump; grows monotonically as runs teach the
    /// handle their secret params (the spawn-time redactor only knows
    /// deck-level secrets).
    redact: Arc<std::sync::Mutex<consolier_core::Redactor>>,
    _child: tokio::process::Child,
}

impl PluginHandle {
    pub async fn spawn(
        name: &str,
        binary: &Path,
        redact: consolier_core::Redactor,
    ) -> Result<Self, HostError> {
        let mut child = tokio::process::Command::new(binary)
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| HostError::Spawn {
                name: name.into(),
                source,
            })?;

        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");

        // Plugin logs go to our stderr, prefixed.
        // Plugin stderr becomes log events — NEVER raw writes: the TUI may
        // own the terminal.
        let redact = Arc::new(std::sync::Mutex::new(redact));
        let log_name = name.to_string();
        let pump_redact = redact.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = pump_redact
                    .lock()
                    .expect("redactor lock poisoned")
                    .redact_str(&line);
                tracing::info!(target: "plugin", plugin = %log_name, "{line}");
            }
        });

        let mut lines = BufReader::new(stdout).lines();

        // Plugin speaks first.
        let first = lines
            .next_line()
            .await
            .map_err(|e| HostError::Handshake(name.into(), e.to_string()))?
            .ok_or_else(|| {
                HostError::Handshake(name.into(), "closed stdout before Hello".into())
            })?;
        let hello: Hello = serde_json::from_str(&first)
            .map_err(|e| HostError::Handshake(name.into(), format!("bad Hello {first:?}: {e}")))?;
        if hello.protocol != proto::PROTOCOL {
            return Err(HostError::Handshake(
                name.into(),
                format!("wrong protocol {:?}", hello.protocol),
            ));
        }
        if hello.protocol_version > proto::PROTOCOL_VERSION {
            return Err(HostError::ProtocolTooNew(
                name.into(),
                hello.protocol_version,
                proto::PROTOCOL_VERSION,
            ));
        }
        let ours = serde_json::to_string(&Hello::ours()).expect("hello serializes");
        stdin
            .write_all(format!("{ours}\n").as_bytes())
            .await
            .map_err(|e| HostError::Handshake(name.into(), e.to_string()))?;

        let pending: Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<PluginMsg>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let route = pending.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<PluginMsg>(&line) else {
                    continue;
                };
                let done = msg.result.is_some() || msg.error.is_some();
                let mut map = route.lock().await;
                if let Some(tx) = map.get(&msg.id) {
                    let _ = tx.send(msg.clone());
                }
                if done {
                    map.remove(&msg.id);
                }
            }
        });

        tracing::info!(target: "plugin", plugin = %name, "spawned");
        let mut handle = PluginHandle {
            name: name.to_string(),
            manifest: Manifest {
                name: name.to_string(),
                version: String::new(),
                protocol_version: hello.protocol_version,
                connectors: vec![],
                permissions: Default::default(),
            },
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            redact,
            _child: child,
        };

        let manifest_value = handle
            .request("describe", Value::Null, |_| {}, None)
            .await?;
        handle.manifest = serde_json::from_value(manifest_value)
            .map_err(|e| HostError::Handshake(name.into(), format!("bad manifest: {e}")))?;
        Ok(handle)
    }

    /// Teach the stderr pump about more secrets (e.g. a run's secret
    /// params, which only exist per-run). Monotonic: secrets are only
    /// ever added for the life of this process.
    pub fn add_redactor(&self, extra: consolier_core::Redactor) {
        let mut guard = self.redact.lock().expect("redactor lock poisoned");
        *guard = guard.merged(&extra);
    }

    async fn send(&self, msg: &HostMsg) -> Result<(), HostError> {
        let line = serde_json::to_string(msg).expect("host msg serializes");
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .map_err(|_| HostError::Gone)?;
        stdin.flush().await.map_err(|_| HostError::Gone)
    }

    /// Send a request, stream lines to `on_line`, await the final result.
    /// Cancellation: pass a token; a fired token sends `cancel` and returns.
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        mut on_line: impl FnMut(&str),
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, HostError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        tracing::debug!(target: "plugin", plugin = %self.name, id, method, "request");
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.pending.lock().await.insert(id, tx);
        self.send(&HostMsg {
            id: Some(id),
            method: method.into(),
            params,
        })
        .await?;

        loop {
            let msg = if let Some(token) = cancel {
                tokio::select! {
                    m = rx.recv() => m,
                    _ = token.cancelled() => {
                        let _ = self
                            .send(&HostMsg {
                                id: None,
                                method: "cancel".into(),
                                params: serde_json::json!({"id": id}),
                            })
                            .await;
                        self.pending.lock().await.remove(&id);
                        return Err(HostError::Failed("cancelled".into()));
                    }
                }
            } else {
                rx.recv().await
            };
            match msg {
                None => return Err(HostError::Gone),
                Some(PluginMsg {
                    stream: Some(ev), ..
                }) => on_line(&ev.line),
                Some(PluginMsg {
                    result: Some(v), ..
                }) => {
                    tracing::debug!(target: "plugin", plugin = %self.name, id, "ok");
                    return Ok(v);
                }
                Some(PluginMsg { error: Some(e), .. }) => {
                    tracing::debug!(target: "plugin", plugin = %self.name, id, error = %e, "failed");
                    return Err(HostError::Failed(e));
                }
                Some(_) => {}
            }
        }
    }

    pub async fn execute(
        &self,
        params: ExecuteParams,
        on_line: impl FnMut(&str),
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, HostError> {
        let params = serde_json::to_value(params).expect("params serialize");
        self.request("execute", params, on_line, cancel).await
    }
}
