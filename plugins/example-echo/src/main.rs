//! The reference plugin: one `echo` connector with `say`, `stream`, `fail` ops.

use consolier_plugin_sdk::{ConnectorSpec, Manifest, Permissions, Plugin, serve_stdio};
use serde_json::{Value, json};

struct Echo;

impl Plugin for Echo {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "echo".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: 1,
            connectors: vec![ConnectorSpec {
                name: "echo".into(),
                doc: "echoes requests back; the hello-world of consolier plugins".into(),
                ops: vec!["say".into(), "stream".into(), "fail".into()],
                config_schema: Value::Null,
                request_schema: Value::Null,
            }],
            permissions: Permissions::default(),
        }
    }

    fn execute(
        &self,
        _connector: Option<&str>,
        op: &str,
        request: Value,
        emit: &mut dyn FnMut(&str),
    ) -> Result<Value, String> {
        match op {
            "say" => Ok(json!({"success": true, "echoed": request})),
            "stream" => {
                let n = request["lines"].as_u64().unwrap_or(3);
                for i in 1..=n {
                    emit(&format!("line {i} of {n}"));
                }
                Ok(json!({"success": true, "lines": n}))
            }
            "fail" => Err(request["message"]
                .as_str()
                .unwrap_or("told to fail")
                .to_string()),
            other => Err(format!("unknown op {other:?}")),
        }
    }
}

fn main() {
    serve_stdio(Echo);
}
