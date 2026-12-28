//! A crashed plugin fails its step with a clear message, and the next call
//! in the same run gets a fresh process.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Crashes on its first `execute` ever, then works; the marker file outlives
/// the process.
const CRASHES_ONCE: &str = r##"#!/bin/sh
printf '%s\n' '{"protocol":"consolier-plugin","protocol_version":1,"features":[]}'
IFS= read -r _hello
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"describe"'*)
      printf '{"id":%s,"result":{"name":"flaky","version":"0.1.0","protocol_version":1,"connectors":[],"permissions":{}}}\n' "$id"
      ;;
    *'"method":"execute"'*)
      [ -e "$HOME/crashed" ] || { : > "$HOME/crashed"; exit 3; }
      printf '{"id":%s,"result":{"success":true}}\n' "$id"
      ;;
  esac
done
"##;

const DECK: &str = r#"
section: Demo
procedures:
  - name: once
    steps:
      - {id: call, plugin: {plugin: flaky, op: go}}
  - name: retried
    steps:
      - {id: call, plugin: {plugin: flaky, op: go}, retry: {attempts: 2, every: 10ms}}
"#;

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

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "consolier-restart-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["bin", "config/consolier", "home", "deck"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        write_executable(&root.join("bin/consolier-plugin-flaky"), CRASHES_ONCE);
        std::fs::write(
            root.join("config/consolier/permissions.toml"),
            "flaky = \"allow\"\n",
        )
        .unwrap();
        std::fs::write(root.join("deck/deck.yaml"), "name: demo\n").unwrap();
        std::fs::write(root.join("deck/demo.yaml"), DECK).unwrap();
        Fixture { root }
    }

    /// Run one procedure; a run that hangs is killed and fails the test.
    fn run(&self, procedure: &str) -> Output {
        let path = std::env::var("PATH").unwrap_or_default();
        let mut child = Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(["run", procedure, "--deck"])
            .arg(self.root.join("deck"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                child.kill().unwrap();
                panic!("`consolier run {procedure}` hung");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait_with_output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn step_fails_with_a_clear_message_when_its_plugin_crashes() {
    let out = Fixture::new("message").run("once");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("plugin flaky exited before it answered"),
        "{text}"
    );
}

#[test]
fn retry_after_a_plugin_crash_uses_a_fresh_process() {
    let out = Fixture::new("retry").run("retried");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
