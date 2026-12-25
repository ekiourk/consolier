//! A plugin's stderr becomes log events; secrets must not survive into them.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use consolier_plugin::PluginHandle;
use consolier_plugin::Redactor;
use consolier_plugin::proto::ExecuteParams;

const SECRET: &str = "STDERRSECRET99";

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl SharedBuf {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Write a minimal fake plugin that logs SECRET to stderr on `execute`.
fn fake_plugin(dir: &std::path::Path) -> PathBuf {
    let script = format!(
        r##"#!/usr/bin/env python3
import json, sys
print(json.dumps({{"protocol": "consolier-plugin", "protocol_version": 1, "features": []}}), flush=True)
sys.stdin.readline()
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if method == "shutdown":
        break
    if method == "describe":
        print(json.dumps({{"id": mid, "result": {{"name": "noisy", "version": "0.1.0", "protocol_version": 1, "connectors": [{{"name": "noisy", "ops": ["boom"]}}], "permissions": {{"network": [], "fs": [], "exec": False, "connectors": []}}}}}}), flush=True)
    elif method == "execute":
        print("leaking {SECRET} to the log", file=sys.stderr, flush=True)
        print(json.dumps({{"id": mid, "result": {{"success": True}}}}), flush=True)
"##
    );
    let path = dir.join("consolier-plugin-noisy");
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[tokio::test]
async fn plugin_stderr_is_redacted_before_logging() {
    let logs = SharedBuf::default();
    let writer_logs = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || writer_logs.clone())
        .finish();
    // Global for this test binary; this file has exactly one test.
    let _ = tracing::subscriber::set_global_default(subscriber);

    let dir = std::env::temp_dir().join(format!(
        "consolier-plugin-stderr-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let binary = fake_plugin(&dir);

    let handle = PluginHandle::spawn("noisy", &binary, Redactor::new(vec![SECRET.to_string()]))
        .await
        .expect("spawn");
    let out = handle
        .execute(
            ExecuteParams {
                connector: None,
                op: "boom".into(),
                request: serde_json::json!({}),
            },
            |_| {},
            None,
        )
        .await
        .expect("execute");
    assert_eq!(out["success"], true);

    // The stderr pump is a background task: poll for the redacted line.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if logs.text().contains("•••") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let text = logs.text();
    assert!(
        text.contains("leaking ••• to the log"),
        "redacted stderr line missing from logs: {text:?}"
    );
    assert!(
        !text.contains(SECRET),
        "plugin stderr leaked the secret into the logs: {text:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
