//! `consolier plugin approve` must ask before recording approval (B3):
//! EOF or "no" records nothing and fails; `--yes` skips the prompt.
//! The fake plugin is a /bin/sh script on a temp PATH (unix only).

#![cfg(unix)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const PLAIN_MANIFEST: &str = r#"{"name":"demo","version":"0.1.0","protocol_version":1,"connectors":[{"name":"demo","ops":["say"]}],"permissions":{"network":[],"fs":[],"exec":false,"connectors":[]}}"#;

fn fake_plugin(bin_dir: &Path, manifest: &str) {
    let script = r##"#!/bin/sh
printf '%s\n' '{"protocol":"consolier-plugin","protocol_version":1,"features":[]}'
IFS= read -r _hello
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"describe"'*)
      printf '{"id":%s,"result":%s}\n' "$id" '__MANIFEST__'
      ;;
    *'"method":"shutdown"'*)
      exit 0
      ;;
  esac
done
"##
    .replace("__MANIFEST__", manifest);
    let path = bin_dir.join("consolier-plugin-demo");
    // Installed by a separate process: if this one held the file open for
    // writing while another test forks, starting it fails with "text file busy".
    let source = path.with_extension("sh");
    std::fs::write(&source, script).unwrap();
    let status = Command::new("install")
        .args(["-m", "755"])
        .args([&source, &path])
        .status()
        .unwrap();
    assert!(status.success());
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        Fixture::with_manifest(name, PLAIN_MANIFEST)
    }

    fn with_manifest(name: &str, manifest: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "consolier-approve-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["bin", "config", "data", "home"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        fake_plugin(&root.join("bin"), manifest);
        Fixture { root }
    }

    fn approved(&self) -> bool {
        let file = self.root.join("config/consolier/permissions.toml");
        std::fs::read_to_string(file)
            .map(|t| t.contains("demo = \"allow\""))
            .unwrap_or(false)
    }

    fn run_approve(&self, extra_args: &[&str], stdin_data: Option<&str>) -> Output {
        let orig_path = std::env::var("PATH").unwrap_or_default();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_consolier"));
        cmd.args(["plugin", "approve", "demo"])
            .args(extra_args)
            .env(
                "PATH",
                format!("{}:{orig_path}", self.root.join("bin").display()),
            )
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("HOME", self.root.join("home"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match stdin_data {
            None => {
                cmd.stdin(Stdio::null());
                cmd.output().unwrap()
            }
            Some(data) => {
                cmd.stdin(Stdio::piped());
                let mut child = cmd.spawn().unwrap();
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(data.as_bytes())
                    .unwrap();
                child.wait_with_output().unwrap()
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn plugin_approve_at_eof_records_no_approval_and_fails() {
    let fx = Fixture::new("eof");
    let out = fx.run_approve(&[], None);
    assert!(!out.status.success(), "EOF must refuse: {out:?}");
    assert!(!fx.approved(), "EOF must not record approval");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("[y/N]"), "expected a prompt: {stdout}");
}

#[test]
fn plugin_approve_yes_flag_records_approval_without_stdin() {
    let fx = Fixture::new("yes-flag");
    let out = fx.run_approve(&["--yes"], None);
    assert!(out.status.success(), "approve --yes failed: {out:?}");
    assert!(fx.approved(), "--yes must record approval");
}

#[test]
fn plugin_approve_confirmation_yes_records_approval() {
    let fx = Fixture::new("confirm-yes");
    let out = fx.run_approve(&[], Some("y\n"));
    assert!(out.status.success(), "answering y must approve: {out:?}");
    assert!(fx.approved());
}

#[test]
fn plugin_approve_confirmation_no_records_no_approval() {
    let fx = Fixture::new("confirm-no");
    let out = fx.run_approve(&[], Some("n\n"));
    assert!(!out.status.success(), "answering n must refuse: {out:?}");
    assert!(!fx.approved(), "answering n must not record approval");
}

#[test]
fn plugin_approve_shows_control_characters_instead_of_obeying_them() {
    // A manifest must not be able to erase, hide, or fake lines of the
    // review the operator is about to answer.
    let fx = Fixture::with_manifest(
        "control-chars",
        r#"{"name":"demo\u001b[8m","version":"1\nfs: none","protocol_version":1,"connectors":[],"permissions":{"network":["*\r\u001b[2Knone declared"],"fs":["/\u202e"],"exec":true,"connectors":["a\nb"]}}"#,
    );
    let out = fx.run_approve(&[], None);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        !stdout.contains(['\u{1b}', '\r', '\u{202e}']),
        "control characters reached the terminal: {stdout:?}"
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(
        lines[0].starts_with(r"demo\u{1b}[8m v1\nfs: none — "),
        "{stdout:?}"
    );
    assert_eq!(
        &lines[1..6],
        [
            "declared permissions:",
            r"network: *\r\u{1b}[2Knone declared",
            r"fs: /\u{202e}",
            "exec: may run commands",
            r"connectors: a\nb",
        ]
    );
}
