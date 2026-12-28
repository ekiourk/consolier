use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use consolier_core::ProcessTree;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::{CancellationToken, DropGuard};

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
    #[error("plugin {0} exited before it answered")]
    Gone(String),
    #[error("plugin {0} did not finish starting within {1:?}")]
    StartTimeout(String, Duration),
}

/// How long a plugin may take to send its Hello and answer `describe`.
/// Generous, so that a slow interpreter on a busy machine still makes it.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a dead plugin's last output may take to arrive. Normally stdout
/// closes at once; it stays open if the plugin left a child process behind.
const EXIT_GRACE: Duration = Duration::from_secs(1);

type Waiting = HashMap<u64, mpsc::UnboundedSender<PluginMsg>>;

/// Requests waiting for an answer. `None` once the plugin is gone, so that a
/// request can never be registered after the last answer was routed.
#[derive(Clone)]
struct Pending(Arc<StdMutex<Option<Waiting>>>);

impl Pending {
    fn new() -> Self {
        Pending(Arc::new(StdMutex::new(Some(HashMap::new()))))
    }

    /// False if the plugin is gone.
    fn add(&self, id: u64, tx: mpsc::UnboundedSender<PluginMsg>) -> bool {
        let mut waiting = self.0.lock().expect("pending lock poisoned");
        waiting.as_mut().map(|map| map.insert(id, tx)).is_some()
    }

    fn remove(&self, id: u64) {
        if let Some(map) = &mut *self.0.lock().expect("pending lock poisoned") {
            map.remove(&id);
        }
    }

    fn route(&self, msg: PluginMsg) {
        if let Some(map) = &mut *self.0.lock().expect("pending lock poisoned") {
            let id = msg.id;
            let done = msg.result.is_some() || msg.error.is_some();
            if let Some(tx) = map.get(&id) {
                let _ = tx.send(msg);
            }
            if done {
                map.remove(&id);
            }
        }
    }

    /// Fail every waiting request, and all later ones.
    fn close(&self) {
        self.0.lock().expect("pending lock poisoned").take();
    }

    fn is_closed(&self) -> bool {
        self.0.lock().expect("pending lock poisoned").is_none()
    }
}

/// The next line, without its line ending; `None` at the end of the stream.
/// Bytes that are not UTF-8 become U+FFFD instead of ending the stream.
async fn next_line(reader: &mut (impl AsyncBufRead + Unpin)) -> std::io::Result<Option<String>> {
    let mut raw = Vec::new();
    if reader.read_until(b'\n', &mut raw).await? == 0 {
        return Ok(None);
    }
    let line = String::from_utf8_lossy(&raw);
    Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()))
}

/// One live plugin process.
pub struct PluginHandle {
    pub name: String,
    pub manifest: Manifest,
    stdin: Arc<Mutex<tokio::process::ChildStdin>>,
    pending: Pending,
    next_id: AtomicU64,
    /// Shared with the stderr pump; grows monotonically as runs teach the
    /// handle their secret params (the spawn-time redactor only knows
    /// deck-level secrets).
    redact: Arc<StdMutex<consolier_core::Redactor>>,
    /// Stops the process when the handle is dropped.
    _stop: DropGuard,
}

impl PluginHandle {
    pub async fn spawn(
        name: &str,
        binary: &Path,
        redact: consolier_core::Redactor,
    ) -> Result<Self, HostError> {
        Self::spawn_within(START_TIMEOUT, name, binary, redact).await
    }

    async fn spawn_within(
        limit: Duration,
        name: &str,
        binary: &Path,
        redact: consolier_core::Redactor,
    ) -> Result<Self, HostError> {
        // On a timeout the unfinished start is dropped, which stops the process.
        tokio::time::timeout(limit, Self::start(name, binary, redact))
            .await
            .unwrap_or_else(|_| Err(HostError::StartTimeout(name.into(), limit)))
    }

    async fn start(
        name: &str,
        binary: &Path,
        redact: consolier_core::Redactor,
    ) -> Result<Self, HostError> {
        let child = tokio::process::Command::new(binary)
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| HostError::Spawn {
                name: name.into(),
                source,
            })?;
        let mut child = ProcessTree::new(child);
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");

        // Plugin logs go to our stderr, prefixed.
        // Plugin stderr becomes log events — NEVER raw writes: the TUI may
        // own the terminal.
        let redact = Arc::new(StdMutex::new(redact));
        let log_name = name.to_string();
        let pump_redact = redact.clone();
        tokio::spawn(async move {
            let mut stderr = BufReader::new(stderr);
            while let Ok(Some(line)) = next_line(&mut stderr).await {
                let line = pump_redact
                    .lock()
                    .expect("redactor lock poisoned")
                    .redact_str(&line);
                tracing::info!(target: "plugin", plugin = %log_name, "{line}");
            }
        });

        let mut stdout = BufReader::new(stdout);

        // Plugin speaks first.
        let first = next_line(&mut stdout)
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

        let pending = Pending::new();
        let stop = CancellationToken::new();
        let (route, stopped) = (pending.clone(), stop.clone());
        let stdin = Arc::new(Mutex::new(stdin));
        let open_stdin = stdin.clone();
        tokio::spawn(async move {
            // Closed only after the child is stopped (locals drop in reverse):
            // a plugin that exits because its stdin closed would leave the
            // processes it started behind.
            let _open_stdin = open_stdin;
            let mut child = child;
            let answers = async {
                while let Ok(Some(line)) = next_line(&mut stdout).await {
                    if let Ok(msg) = serde_json::from_str::<PluginMsg>(&line) {
                        route.route(msg);
                    }
                }
            };
            let exit = async {
                let _ = child.wait().await;
                tokio::time::sleep(EXIT_GRACE).await;
            };
            tokio::select! {
                _ = answers => {}
                _ = exit => {}
                _ = stopped.cancelled() => {}
            }
            route.close();
            child.stop().await;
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
            stdin,
            pending,
            next_id: AtomicU64::new(1),
            redact,
            _stop: stop.drop_guard(),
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

    /// Whether the process has exited or closed its stdout; every request to
    /// this handle fails from then on.
    pub fn is_gone(&self) -> bool {
        self.pending.is_closed()
    }

    fn gone(&self) -> HostError {
        HostError::Gone(self.name.clone())
    }

    async fn send(&self, msg: &HostMsg) -> Result<(), HostError> {
        let line = serde_json::to_string(msg).expect("host msg serializes");
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .map_err(|_| self.gone())?;
        stdin.flush().await.map_err(|_| self.gone())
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
        if !self.pending.add(id, tx) {
            return Err(self.gone());
        }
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
                        self.pending.remove(id);
                        return Err(HostError::Failed("cancelled".into()));
                    }
                }
            } else {
                rx.recv().await
            };
            match msg {
                None => return Err(self.gone()),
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_support::write_executable;
    use std::path::PathBuf;

    const LIMIT: Duration = Duration::from_secs(1);
    const HELLO: &str = r#"echo '{"protocol":"consolier-plugin","protocol_version":1}'"#;

    /// A plugin script that records its process id in `pid`.
    struct Script {
        dir: PathBuf,
    }

    impl Script {
        fn new(name: &str, body: &str) -> Script {
            let dir = std::env::temp_dir().join(format!(
                "consolier-plugin-start-test-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let pid = dir.join("pid");
            let script = format!("#!/bin/sh\necho $$ > {}\n{body}\n", pid.display());
            write_executable(&dir.join("plugin"), &script);
            Script { dir }
        }

        /// The start error; a start that ignores its limit fails the test.
        async fn start_error(&self) -> HostError {
            let binary = self.dir.join("plugin");
            let start = PluginHandle::spawn_within(LIMIT, "slow", &binary, Default::default());
            tokio::time::timeout(Duration::from_secs(10), start)
                .await
                .expect("starting the plugin hung")
                .err()
                .expect("the plugin started")
        }

        fn is_running(&self) -> bool {
            let pid = std::fs::read_to_string(self.dir.join("pid")).unwrap();
            std::process::Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        }
    }

    impl Drop for Script {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn plugin_that_never_says_hello_times_out() {
        let error = Script::new("silent", "exec sleep 15").start_error().await;
        assert_eq!(
            error.to_string(),
            "plugin slow did not finish starting within 1s"
        );
    }

    #[tokio::test]
    async fn plugin_that_never_describes_itself_times_out() {
        let script = Script::new("no-describe", &format!("{HELLO}\nexec sleep 15"));
        let error = script.start_error().await;
        assert!(matches!(error, HostError::StartTimeout(_, LIMIT)));
    }

    #[tokio::test]
    async fn plugin_that_times_out_is_stopped() {
        let script = Script::new("stopped", &format!("{HELLO}\nexec sleep 15"));
        script.start_error().await;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while script.is_running() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!script.is_running());
    }
}
