//! A plugin's stderr becomes log events; secrets must not survive into them.
//! The fake plugin is a /bin/sh script so the test needs no python3.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use consolier_plugin::PluginHandle;
use consolier_plugin::Redactor;
use consolier_plugin::proto::ExecuteParams;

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

/// Write a minimal fake plugin that logs two secrets to stderr on `execute`.
fn fake_plugin(dir: &std::path::Path) -> PathBuf {
    let script = r##"#!/bin/sh
printf '%s\n' '{"protocol":"consolier-plugin","protocol_version":1,"features":[]}'
IFS= read -r _hello
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"execute"'*)
      printf 'profile __PROFILE_SECRET__\n' >&2
      printf 'param __PARAM_SECRET__\n' >&2
      printf '{"id":%s,"result":{"success":true}}\n' "$id"
      ;;
    *'"method":"describe"'*)
      printf '{"id":%s,"result":{"name":"noisy","version":"0.1.0","protocol_version":1,"connectors":[{"name":"noisy","ops":["boom"]}],"permissions":{"network":[],"fs":[],"exec":false,"connectors":[]}}}\n' "$id"
      ;;
    *'"method":"shutdown"'*)
      exit 0
      ;;
  esac
done
"##
    .replace("__PROFILE_SECRET__", "PROFILESECRET99")
    .replace("__PARAM_SECRET__", "PARAMSECRET99");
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

    // The spawn-time redactor knows the deck/profile secret. The secret
    // *param* only exists for this run — plugins are taught about it via
    // add_redactor before they execute (the router does this from the
    // call context, which carries the run's augmented redactor).
    let handle = PluginHandle::spawn(
        "noisy",
        &binary,
        Redactor::new(vec!["PROFILESECRET99".to_string()]),
    )
    .await
    .expect("spawn");
    handle.add_redactor(Redactor::new(vec!["PARAMSECRET99".to_string()]));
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

    // The stderr pump is a background task: poll for the redacted lines.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let text = logs.text();
        if text.contains("profile •••") && text.contains("param •••") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let text = logs.text();
    assert!(
        text.contains("profile •••"),
        "profile secret not redacted in plugin stderr logs: {text:?}"
    );
    assert!(
        text.contains("param •••"),
        "param secret not redacted in plugin stderr logs: {text:?}"
    );
    assert!(
        !text.contains("PROFILESECRET99") && !text.contains("PARAMSECRET99"),
        "plugin stderr leaked a secret into the logs: {text:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
