//! Plugin authoring in Rust: implement [`Plugin`], call [`serve_stdio`] from
//! `main`. Any other language can implement the newline-delimited JSON
//! protocol directly — see `docs/PLUGINS.md`.

use std::io::{BufRead, Write};

pub use consolier_plugin::proto::{ConnectorSpec, Manifest, Permissions};
use consolier_plugin::proto::{ExecuteParams, Hello, HostMsg, PluginMsg, StreamEvent};
use serde_json::Value;

pub trait Plugin {
    fn manifest(&self) -> Manifest;

    /// Handle one call. `emit` streams a line to the operator's run pane.
    fn execute(
        &self,
        connector: Option<&str>,
        op: &str,
        request: Value,
        emit: &mut dyn FnMut(&str),
    ) -> Result<Value, String>;

    fn validate_config(&self, _connector: &str, _config: Value) -> Result<(), String> {
        Ok(())
    }
}

fn write_line(out: &mut impl Write, msg: &PluginMsg) {
    if let Ok(line) = serde_json::to_string(msg) {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

/// Run the stdio protocol until the host closes stdin or sends `shutdown`.
/// v1 handles requests serially; `cancel` notifications are ignored.
pub fn serve_stdio(plugin: impl Plugin) {
    let stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();

    // We speak first.
    let hello = serde_json::to_string(&Hello::ours()).expect("hello serializes");
    let _ = writeln!(stdout, "{hello}");
    let _ = stdout.flush();

    let mut lines = stdin.lines();

    // Host's Hello.
    let Some(Ok(first)) = lines.next() else {
        return;
    };
    let Ok(host_hello) = serde_json::from_str::<Hello>(&first) else {
        eprintln!("bad host hello: {first}");
        return;
    };
    if host_hello.protocol != consolier_plugin::proto::PROTOCOL {
        return;
    }

    for line in lines {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<HostMsg>(&line) else {
            continue;
        };
        match (msg.id, msg.method.as_str()) {
            (_, "shutdown") => break,
            (None, _) => {} // notifications (cancel) ignored in v1
            (Some(id), "describe") => {
                let manifest = serde_json::to_value(plugin.manifest()).unwrap_or(Value::Null);
                write_line(
                    &mut stdout,
                    &PluginMsg {
                        id,
                        stream: None,
                        result: Some(manifest),
                        error: None,
                    },
                );
            }
            (Some(id), "validate_config") => {
                let connector = msg.params["connector"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let config = msg.params["config"].clone();
                let out = match plugin.validate_config(&connector, config) {
                    Ok(()) => PluginMsg {
                        id,
                        stream: None,
                        result: Some(Value::Bool(true)),
                        error: None,
                    },
                    Err(e) => PluginMsg {
                        id,
                        stream: None,
                        result: None,
                        error: Some(e),
                    },
                };
                write_line(&mut stdout, &out);
            }
            (Some(id), "execute") => {
                let Ok(params) = serde_json::from_value::<ExecuteParams>(msg.params) else {
                    write_line(
                        &mut stdout,
                        &PluginMsg {
                            id,
                            stream: None,
                            result: None,
                            error: Some("bad execute params".into()),
                        },
                    );
                    continue;
                };
                let mut out_ref = &mut stdout;
                let mut emit = |line: &str| {
                    write_line(
                        &mut out_ref,
                        &PluginMsg {
                            id,
                            stream: Some(StreamEvent {
                                line: line.to_string(),
                            }),
                            result: None,
                            error: None,
                        },
                    );
                };
                let outcome = plugin.execute(
                    params.connector.as_deref(),
                    &params.op,
                    params.request,
                    &mut emit,
                );
                let out = match outcome {
                    Ok(v) => PluginMsg {
                        id,
                        stream: None,
                        result: Some(v),
                        error: None,
                    },
                    Err(e) => PluginMsg {
                        id,
                        stream: None,
                        result: None,
                        error: Some(e),
                    },
                };
                write_line(&mut stdout, &out);
            }
            (Some(id), other) => {
                write_line(
                    &mut stdout,
                    &PluginMsg {
                        id,
                        stream: None,
                        result: None,
                        error: Some(format!("unknown method {other:?}")),
                    },
                );
            }
        }
    }
}
