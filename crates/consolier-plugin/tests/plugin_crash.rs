//! A plugin that dies or sends bytes that are not UTF-8 must fail or finish
//! the call, never hang it. Plugins are /bin/sh scripts, and every wait has a
//! deadline, so a hang fails the test instead of blocking the suite.

#![cfg(unix)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use consolier_plugin::proto::ExecuteParams;
use consolier_plugin::{HostError, PluginHandle, Redactor};
use serde_json::Value;

const DEADLINE: Duration = Duration::from_secs(10);

/// A running fake plugin whose reaction to `execute` is a shell snippet;
/// `$id` holds the request id.
struct Fixture {
    dir: PathBuf,
    plugin: PluginHandle,
}

impl Fixture {
    async fn new(name: &str, on_execute: &str) -> Fixture {
        let script = r##"#!/bin/sh
printf '%s\n' '{"protocol":"consolier-plugin","protocol_version":1,"features":[]}'
IFS= read -r _hello
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"describe"'*)
      printf '{"id":%s,"result":{"name":"fake","version":"0.1.0","protocol_version":1,"connectors":[],"permissions":{}}}\n' "$id"
      ;;
    *'"method":"execute"'*)
      __ON_EXECUTE__
      ;;
  esac
done
"##
        .replace("__ON_EXECUTE__", on_execute);
        let dir = std::env::temp_dir().join(format!(
            "consolier-plugin-crash-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let binary = dir.join("consolier-plugin-fake");
        write_executable(&binary, &script);
        let plugin = within_deadline(PluginHandle::spawn("fake", &binary, Redactor::default()))
            .await
            .unwrap();
        Fixture { dir, plugin }
    }

    async fn execute(&self) -> Result<Value, HostError> {
        let params = ExecuteParams {
            connector: None,
            op: "go".into(),
            request: Value::Null,
        };
        within_deadline(self.plugin.execute(params, |_| {}, None)).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Installed by a separate process: if this one held the file open for
/// writing while another test forks, starting it fails with "text file busy".
fn write_executable(path: &Path, script: &str) {
    let source = path.with_extension("sh");
    std::fs::write(&source, script).unwrap();
    let status = Command::new("install")
        .args(["-m", "755"])
        .args([source.as_path(), path])
        .status()
        .unwrap();
    assert!(status.success());
}

async fn within_deadline<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(DEADLINE, work)
        .await
        .expect("the plugin call hung")
}

/// Whether the process exists and is not just waiting to be reaped.
fn is_running(pid: u64) -> bool {
    let ps = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8(ps.stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

async fn wait_until_stopped(pid: u64) {
    within_deadline(async {
        while is_running(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

#[tokio::test]
async fn crash_during_a_request_fails_the_request() {
    let fixture = Fixture::new("mid-request", "exit 3").await;
    let result = fixture.execute().await;
    assert!(matches!(result, Err(HostError::Gone(name)) if name == "fake"));
}

#[tokio::test]
async fn request_after_a_crash_fails() {
    let fixture = Fixture::new("after-crash", "exit 3").await;
    let _crash = fixture.execute().await;
    let result = fixture.execute().await;
    assert!(matches!(result, Err(HostError::Gone(_))));
}

#[tokio::test]
async fn crash_is_noticed_when_a_child_process_keeps_stdout_open() {
    let fixture = Fixture::new("open-stdout", "sleep 15 & exit 3").await;
    let result = fixture.execute().await;
    assert!(matches!(result, Err(HostError::Gone(_))));
}

#[tokio::test]
async fn answer_written_just_before_exiting_is_delivered() {
    let on_execute = r#"printf '{"id":%s,"result":"done"}\n' "$id"; exit 0"#;
    let fixture = Fixture::new("last-words", on_execute).await;
    assert_eq!(fixture.execute().await.unwrap(), "done");
}

#[tokio::test]
async fn invalid_utf8_in_an_answer_is_replaced() {
    let on_execute = r#"printf '{"id":%s,"result":"a\377b"}\n' "$id""#;
    let fixture = Fixture::new("bad-answer", on_execute).await;
    assert_eq!(fixture.execute().await.unwrap(), "a\u{fffd}b");
}

#[tokio::test]
async fn plugin_can_keep_logging_after_invalid_utf8_on_stderr() {
    // 1 MiB of log after the bad byte is more than a pipe holds, so it can
    // only be written if stderr is still being read. The answer is the exit
    // status of that write.
    let on_execute = r#"{ printf '\377\n'; head -c 1048576 /dev/zero | tr '\0' x; } >&2
      printf '{"id":%s,"result":%s}\n' "$id" "$?""#;
    let fixture = Fixture::new("bad-stderr", on_execute).await;
    assert_eq!(fixture.execute().await.unwrap(), 0);
}

#[tokio::test]
async fn dropping_the_handle_stops_the_plugin() {
    let on_execute = r#"printf '{"id":%s,"result":%s}\n' "$id" "$$""#;
    let fixture = Fixture::new("drop", on_execute).await;
    let pid = fixture.execute().await.unwrap().as_u64().unwrap();
    assert!(is_running(pid));
    drop(fixture);
    wait_until_stopped(pid).await;
}

#[tokio::test]
async fn dropping_the_handle_stops_what_the_plugin_started() {
    let on_execute = r#"sleep 60 & printf '{"id":%s,"result":%s}\n' "$id" "$!""#;
    let fixture = Fixture::new("drop-children", on_execute).await;
    let pid = fixture.execute().await.unwrap().as_u64().unwrap();
    assert!(is_running(pid));
    drop(fixture);
    wait_until_stopped(pid).await;
}
