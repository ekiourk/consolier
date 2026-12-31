use std::process::Stdio;

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError, ProcessTree};
use consolier_spec::ExecCall;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};

pub struct ExecConnector;

/// Read a child's output to its end, streaming each line. Bytes that are not
/// UTF-8 become U+FFFD: stopping there would lose the rest of the output and
/// block the child once the pipe fills.
async fn read_output(pipe: impl AsyncRead + Unpin, ctx: &CallCtx) -> std::io::Result<String> {
    let mut reader = BufReader::new(pipe);
    let mut output = String::new();
    let mut raw = Vec::new();
    while reader.read_until(b'\n', &mut raw).await? > 0 {
        let line = match raw.strip_suffix(b"\n") {
            Some(line) => line.strip_suffix(b"\r").unwrap_or(line),
            None => &raw,
        };
        let line = String::from_utf8_lossy(line);
        ctx.emit_line(&*line);
        output.push_str(&line);
        output.push('\n');
        raw.clear();
    }
    Ok(output)
}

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
            .stderr(Stdio::piped());
        if let Some(cwd) = &call.cwd {
            cmd.current_dir(cwd);
        }

        // Dropped on a timeout, which stops whatever the command started too.
        let mut child = ProcessTree::new(
            cmd.spawn()
                .map_err(|e| ConnectorError::Failed(format!("exec {:?}: {e}", argv[0])))?,
        );

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let feed = async {
            if let (Some(text), Some(mut stdin)) = (&call.stdin, stdin) {
                // A command may exit without reading all its input.
                let _ = stdin.write_all(text.as_bytes()).await;
            }
        };

        // Input, output and exit are handled together: a command can block on
        // any of them until another one moves.
        let finished = {
            let finish = async {
                tokio::try_join!(
                    read_output(stdout, ctx),
                    read_output(stderr, ctx),
                    child.wait()
                )
            };
            tokio::pin!(feed, finish);
            let mut feeding = true;
            loop {
                tokio::select! {
                    result = &mut finish => break Some(result),
                    _ = &mut feed, if feeding => feeding = false,
                    _ = ctx.cancel.cancelled() => break None,
                }
            }
        };
        let (stdout, stderr, status) = match finished {
            Some(result) => result.map_err(|e| ConnectorError::Failed(e.to_string()))?,
            None => {
                child.stop().await;
                return Err(ConnectorError::Cancelled);
            }
        };

        let exit_code = status.code().unwrap_or(-1);
        let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        let error = (!status.success()).then(|| {
            let exited = format!("{:?} exited with {exit_code}", argv[0]);
            // Whole, as half of a secret would not be masked.
            let said = stderr.lines().rfind(|line| !line.trim().is_empty());
            said.map_or(exited.clone(), |line| format!("{exited}: {line}"))
        });
        Ok(json!({
            "success": status.success(),
            "exit_code": exit_code,
            "stdout": stdout,
            "stderr": stderr,
            "json": parsed,
            "error": error,
        }))
    }
}
