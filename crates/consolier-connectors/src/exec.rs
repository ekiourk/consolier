use std::process::Stdio;

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::ExecCall;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub struct ExecConnector;

#[async_trait]
impl Connector for ExecConnector {
    fn kind(&self) -> &'static str {
        "exec"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: ExecCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        if call.cmd.is_empty() {
            return Err(ConnectorError::Failed("exec: empty cmd".into()));
        }

        let mut argv = call.cmd.clone();
        if call.sudo {
            argv.insert(0, "sudo".into());
        }
        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .envs(call.env.iter())
            .stdin(if call.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &call.cwd {
            cmd.current_dir(cwd);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| ConnectorError::Failed(format!("exec {:?}: {e}", argv[0])))?;

        if let (Some(text), Some(mut stdin)) = (&call.stdin, child.stdin.take()) {
            let text = text.clone();
            let _ = stdin.write_all(text.as_bytes()).await;
        }

        let mut stdout_lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        let mut stderr_lines = BufReader::new(child.stderr.take().expect("piped")).lines();
        let mut stdout = String::new();
        let mut stderr = String::new();
        let mut stdout_done = false;
        let mut stderr_done = false;

        while !(stdout_done && stderr_done) {
            tokio::select! {
                line = stdout_lines.next_line(), if !stdout_done => match line {
                    Ok(Some(line)) => {
                        ctx.emit_line(&line);
                        stdout.push_str(&line);
                        stdout.push('\n');
                    }
                    _ => stdout_done = true,
                },
                line = stderr_lines.next_line(), if !stderr_done => match line {
                    Ok(Some(line)) => {
                        ctx.emit_line(&line);
                        stderr.push_str(&line);
                        stderr.push('\n');
                    }
                    _ => stderr_done = true,
                },
                _ = ctx.cancel.cancelled() => {
                    let _ = child.kill().await;
                    return Err(ConnectorError::Cancelled);
                }
            }
        }

        let status = tokio::select! {
            status = child.wait() => status.map_err(|e| ConnectorError::Failed(e.to_string()))?,
            _ = ctx.cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(ConnectorError::Cancelled);
            }
        };

        let exit_code = status.code().unwrap_or(-1);
        let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        Ok(json!({
            "success": status.success(),
            "exit_code": exit_code,
            "stdout": stdout,
            "stderr": stderr,
            "json": parsed,
            "error": if status.success() { Value::Null } else {
                Value::String(format!("{:?} exited with {exit_code}", argv[0]))
            },
        }))
    }
}
