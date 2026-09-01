use consolier_spec::{Deck, View};
use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::connector::{CallCtx, Registry};

/// Fetch every source of a view once. Failures land in the value
/// (`{success: false, error}`), never abort the snapshot.
pub async fn snapshot_view(
    registry: &Registry,
    deck: &Deck,
    view: &View,
    profile: &Value,
    redact: &crate::secrets::Redactor,
) -> IndexMap<String, Value> {
    let ctx = json!({
        "profile": profile,
        "env": std::env::vars().map(|(k, v)| (k, Value::String(v)))
            .collect::<serde_json::Map<String, Value>>(),
    });

    let mut out = IndexMap::new();
    for (name, call) in &view.sources {
        let mut value = run_source(registry, deck, call, &ctx).await;
        redact.redact_value(&mut value);
        out.insert(name.clone(), value);
    }
    out
}

fn source_payload(call: &consolier_spec::Call) -> Option<(&'static str, Value)> {
    macro_rules! first {
        ($($field:ident),*) => {
            $(if let Some(c) = &call.$field {
                return Some((stringify!($field), serde_json::to_value(c).expect("call serializes")));
            })*
        };
    }
    first!(exec, net, http, kubernetes, sql, grpc, plugin);
    None
}

async fn run_source(
    registry: &Registry,
    deck: &Deck,
    call: &consolier_spec::Call,
    ctx: &Value,
) -> Value {
    let Some((kind, mut payload)) = source_payload(call) else {
        return json!({"success": false, "error": "source has no connector call"});
    };
    let Some(connector) = registry.get(kind) else {
        return json!({"success": false, "error": format!("connector {kind:?} not available")});
    };
    if let Err(e) = render(&mut payload, ctx) {
        return json!({"success": false, "error": format!("template error: {e}")});
    }
    let call_ctx = CallCtx {
        cancel: CancellationToken::new(),
        timeout: Some(std::time::Duration::from_secs(30)),
        emit: None,
        connections: deck.meta.connections.clone(),
    };
    match connector.execute(payload, &call_ctx).await {
        Ok(v) => v,
        Err(e) => json!({"success": false, "error": e.to_string()}),
    }
}

fn render(value: &mut Value, ctx: &Value) -> Result<(), String> {
    match value {
        Value::String(s) => {
            if s.contains("{{") || s.contains("{%") {
                *s = consolier_expr::template_render(s, ctx)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter_mut().try_for_each(|i| render(i, ctx)),
        Value::Object(map) => map.values_mut().try_for_each(|v| render(v, ctx)),
        _ => Ok(()),
    }
}
