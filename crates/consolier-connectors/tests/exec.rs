//! The exec connector against real child processes: output decoding, stdin
//! delivery, cancellation and stopping what a command started. Every call has a deadline, so a deadlock fails
//! the test instead of hanging the suite.

#![cfg(all(feature = "exec", unix))]

use std::time::Duration;

use consolier_core::{CallCtx, ConnectorError};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_util::sync::CancellationToken;

/// 8 MiB: more than both pipes can hold even if a tool raises them to Linux's
/// default 1 MiB limit, so a side that stops reading blocks the writer.
const MORE_THAN_THE_PIPES: usize = 8_388_608;

async fn exec_with(payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
    let registry = consolier_connectors::builtin_registry();
    let connector = registry.get("exec").unwrap();
    tokio::time::timeout(Duration::from_secs(10), connector.execute(payload, ctx))
        .await
        .expect("exec did not finish: deadlock")
}

fn ctx() -> CallCtx {
    CallCtx {
        cancel: CancellationToken::new(),
        timeout: None,
        emit: None,
        connections: Default::default(),
        redact: Default::default(),
    }
}

async fn exec(payload: Value) -> Value {
    exec_with(payload, &ctx()).await.unwrap()
}

/// Run a shell script and collect the lines streamed to the run pane.
async fn streamed_lines(script: &str) -> Vec<String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = CallCtx {
        emit: Some(tx),
        ..ctx()
    };
    exec_with(json!({"cmd": ["sh", "-c", script]}), &ctx)
        .await
        .unwrap();
    drop(ctx);
    drain(&mut rx)
}

fn drain(rx: &mut UnboundedReceiver<String>) -> Vec<String> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

#[tokio::test]
async fn invalid_utf8_in_stdout_is_replaced_and_later_lines_are_kept() {
    let out = exec(json!({"cmd": ["sh", "-c", r"printf 'one\nb\377d\nthree\n'"]})).await;
    assert_eq!(out["stdout"], "one\nb\u{fffd}d\nthree\n");
}

#[tokio::test]
async fn invalid_utf8_in_stderr_is_replaced_and_later_lines_are_kept() {
    let out = exec(json!({"cmd": ["sh", "-c", r"printf 'b\377d\nlast\n' >&2"]})).await;
    assert_eq!(out["stderr"], "b\u{fffd}d\nlast\n");
}

#[tokio::test]
async fn lines_after_invalid_utf8_are_still_streamed() {
    let lines = streamed_lines(r"printf 'b\377d\nlast\n'").await;
    assert_eq!(lines, ["b\u{fffd}d", "last"]);
}

#[tokio::test]
async fn large_output_after_invalid_utf8_does_not_hang() {
    // 8 MiB of zero bytes turned into "x", after a line that is not UTF-8.
    let script = r"printf '\377\n'; head -c 8388608 /dev/zero | tr '\0' x";
    let out = exec(json!({"cmd": ["sh", "-c", script]})).await;
    // U+FFFD is 3 bytes, then two newlines around the 8 MiB line.
    assert_eq!(
        out["stdout"].as_str().unwrap().len(),
        3 + 1 + MORE_THAN_THE_PIPES + 1
    );
}

#[tokio::test]
async fn crlf_line_endings_are_normalised() {
    let out = exec(json!({"cmd": ["printf", r"one\r\ntwo\r\n"]})).await;
    assert_eq!(out["stdout"], "one\ntwo\n");
}

#[tokio::test]
async fn large_stdin_is_echoed_back_in_full() {
    let line = "x".repeat(MORE_THAN_THE_PIPES);
    let out = exec(json!({"cmd": ["cat"], "stdin": line})).await;
    // The connector ends every output line with a newline.
    assert_eq!(
        out["stdout"].as_str().unwrap().len(),
        MORE_THAN_THE_PIPES + 1
    );
}

#[tokio::test]
async fn command_that_ignores_large_stdin_succeeds() {
    let out = exec(json!({"cmd": ["true"], "stdin": "x".repeat(MORE_THAN_THE_PIPES)})).await;
    assert_eq!(out["success"], true);
}

#[tokio::test]
async fn stdin_is_delivered_in_full_after_the_command_closes_its_output() {
    // Exits 0 only if every byte arrived.
    let script = r#"exec >&- 2>&-; test "$(wc -c)" -eq 8388608"#;
    let stdin = "x".repeat(MORE_THAN_THE_PIPES);
    let out = exec(json!({"cmd": ["sh", "-c", script], "stdin": stdin})).await;
    assert_eq!(out["exit_code"], 0);
}

#[tokio::test]
async fn cancelling_works_while_stdin_is_blocked() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = CallCtx {
        emit: Some(tx),
        ..ctx()
    };
    let cancel = ctx.cancel.clone();
    // The command never reads stdin; cancel as soon as it is known to run.
    let payload = json!({
        "cmd": ["sh", "-c", "echo ready; exec sleep 60"],
        "stdin": "x".repeat(MORE_THAN_THE_PIPES),
    });
    let (result, ()) = tokio::join!(exec_with(payload, &ctx), async {
        rx.recv().await;
        cancel.cancel();
    });
    assert!(matches!(result, Err(ConnectorError::Cancelled)));
}

#[tokio::test]
async fn failing_command_reports_its_exit_code_and_stderr() {
    let out = exec(json!({"cmd": ["sh", "-c", "echo broken >&2; exit 3"]})).await;
    assert_eq!(
        (&out["success"], &out["exit_code"], &out["stderr"]),
        (&json!(false), &json!(3), &json!("broken\n"))
    );
}

/// Starts a process two levels below the command, prints its id, and waits.
const STARTS_A_GRANDCHILD: &str = r#"sh -c 'sleep 60 & echo $!; wait'; true"#;

/// Whether the process exists and is not just waiting to be reaped.
fn is_running(pid: &str) -> bool {
    let ps = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8(ps.stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

async fn wait_until_stopped(pid: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while is_running(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a process started by the command is still running");
}

#[tokio::test]
async fn timing_out_stops_everything_the_command_started() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = CallCtx {
        emit: Some(tx),
        ..ctx()
    };
    // The runner enforces a timeout by dropping the call, as `select!` does
    // here once the process id has been printed.
    let pid = tokio::select! {
        pid = rx.recv() => pid.unwrap(),
        _ = exec_with(json!({"cmd": ["sh", "-c", STARTS_A_GRANDCHILD]}), &ctx) => unreachable!(),
    };
    wait_until_stopped(&pid).await;
}

#[tokio::test]
async fn cancelling_stops_everything_the_command_started() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = CallCtx {
        emit: Some(tx),
        ..ctx()
    };
    let cancel = ctx.cancel.clone();
    let payload = json!({"cmd": ["sh", "-c", STARTS_A_GRANDCHILD]});
    let (_, pid) = tokio::join!(exec_with(payload, &ctx), async {
        let pid = rx.recv().await.unwrap();
        cancel.cancel();
        pid
    });
    wait_until_stopped(&pid).await;
}

#[tokio::test]
async fn command_stays_in_our_process_group() {
    // From another group, `sudo` and `ssh` could not ask for a password, and
    // Ctrl-C in the terminal would not reach the command.
    let ours = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    let ours = String::from_utf8(ours.stdout).unwrap();
    let out = exec(json!({"cmd": ["sh", "-c", "ps -o pgid= -p $$"]})).await;
    assert_eq!(out["stdout"].as_str().unwrap().trim(), ours.trim());
}

/// The error of a shell command that ends with 3.
async fn error_of(script: &str) -> String {
    let script = format!("{script}; exit 3");
    let out = exec(json!({"cmd": ["sh", "-c", script]})).await;
    out["error"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn error_says_what_the_command_said_last() {
    let error = error_of(r"printf 'Traceback:\n  line 1\nno such zone\n\n' >&2").await;
    assert_eq!(error, r#""sh" exited with 3: no such zone"#);
}

#[tokio::test]
async fn error_of_a_silent_command_is_its_exit_code() {
    let error = error_of("echo only output; echo '  ' >&2").await;
    assert_eq!(error, r#""sh" exited with 3"#);
}
