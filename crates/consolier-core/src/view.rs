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

    let started = std::time::Instant::now();
    let mut out = IndexMap::new();
    for (name, call) in &view.sources {
        let mut value = run_source(registry, deck, call, &ctx, redact).await;
        redact.redact_value(&mut value);
        if let Some(err) = value.get("error").and_then(Value::as_str)
            && value.get("success") == Some(&Value::Bool(false))
        {
            tracing::warn!(target: "view", view = %view.name, source = %name, "{err}");
        }
        out.insert(name.clone(), value);
    }
    tracing::debug!(target: "view", view = %view.name, sources = out.len(),
        ms = started.elapsed().as_millis() as u64, "refreshed");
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
    redact: &crate::secrets::Redactor,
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
        redact: redact.clone(),
    };
    let result = match connector.execute(payload, &call_ctx).await {
        Ok(v) => v,
        Err(e) => return json!({"success": false, "error": e.to_string()}),
    };
    let ok = result
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    match (&call.transform, ok) {
        (Some(t), true) => match consolier_expr::jq_eval(t, &result) {
            Ok(mut out) if out.len() == 1 => out.remove(0),
            Ok(out) => Value::Array(out),
            Err(e) => json!({"success": false, "error": format!("transform error: {e}")}),
        },
        _ => result,
    }
}

/// Run a param's `choices_from` call and shape the result into option strings.
/// With a `transform`, its output stream IS the options; without one, a JSON
/// array result (or `.json` array, or stdout lines) is used.
pub async fn fetch_choices(
    registry: &Registry,
    deck: &Deck,
    call: &consolier_spec::Call,
    profile: &Value,
    redact: &crate::secrets::Redactor,
) -> Result<Vec<String>, String> {
    let ctx = json!({
        "profile": profile,
        "env": std::env::vars().map(|(k, v)| (k, Value::String(v)))
            .collect::<serde_json::Map<String, Value>>(),
    });
    let value = run_source(registry, deck, call, &ctx, redact).await;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        let err = redact.redact_str(
            value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("choices call failed"),
        );
        tracing::warn!(target: "choices", "{err}");
        return Err(err);
    }
    let items: Vec<Value> = match &value {
        Value::Array(items) => items.clone(),
        Value::Object(map) => match map.get("json") {
            Some(Value::Array(items)) => items.clone(),
            _ => match map.get("stdout").and_then(Value::as_str) {
                Some(stdout) => stdout
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_string()))
                    .collect(),
                None => return Err("choices result is not a list (add a `transform`)".into()),
            },
        },
        other => vec![other.clone()],
    };
    // Options stay RAW: they are values the form will submit, and masking
    // them here would submit "•••" in place of the real choice. The form
    // masks at display time instead. (Error messages above are redacted.)
    let options: Vec<String> = items
        .into_iter()
        .map(|v| match v {
            Value::String(s) => s,
            other => other.to_string(),
        })
        .collect();
    tracing::debug!(target: "choices", count = options.len(), "fetched");
    Ok(options)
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

#[cfg(test)]
mod tests {
    use super::fetch_choices;
    use crate::connector::{CallCtx, Connector, ConnectorError, Registry};
    use serde_json::{Value, json};

    struct FakeExec;
    #[async_trait::async_trait]
    impl Connector for FakeExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true,
                "json": [{"unit": "sshd.service"}, {"unit": "cron.service"}],
                "stdout": "raw line\n"}))
        }
    }

    struct SecretExec;
    #[async_trait::async_trait]
    impl Connector for SecretExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true,
                "json": ["sshd.service", "CHOICESECRET99"],
                "stdout": "raw\n"}))
        }
    }

    struct FailingExec;
    #[async_trait::async_trait]
    impl Connector for FailingExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": false,
                "error": "lookup failed for CHOICESECRET99"}))
        }
    }

    fn secret_redactor() -> crate::secrets::Redactor {
        crate::secrets::Redactor::new(vec!["CHOICESECRET99".to_string()])
    }

    fn deck() -> consolier_spec::Deck {
        consolier_spec::Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
            sections: vec![],
        }
    }

    #[tokio::test]
    async fn transform_output_becomes_the_options() {
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(FakeExec));
        let call: consolier_spec::Call =
            serde_json::from_value(json!({"exec": {"cmd": ["x"]}, "transform": ".json[].unit"}))
                .unwrap();
        let out = fetch_choices(
            &registry,
            &deck(),
            &call,
            &json!({}),
            &crate::secrets::Redactor::default(),
        )
        .await
        .unwrap();
        assert_eq!(out, vec!["sshd.service", "cron.service"]);
    }

    #[tokio::test]
    async fn without_transform_json_array_then_stdout_lines() {
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(FakeExec));
        let call: consolier_spec::Call =
            serde_json::from_value(json!({"exec": {"cmd": ["x"]}})).unwrap();
        let out = fetch_choices(
            &registry,
            &deck(),
            &call,
            &json!({}),
            &crate::secrets::Redactor::default(),
        )
        .await
        .unwrap();
        // .json is an array of objects: stringified as JSON.
        assert_eq!(out[0], "{\"unit\":\"sshd.service\"}");
    }

    #[tokio::test]
    async fn fetch_choices_returns_raw_options_so_they_can_be_submitted() {
        // Options are values, not display text: redacting them here would
        // make the form submit "•••" instead of the real option. Masking
        // is the form's job at render time; errors stay redacted (below).
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(SecretExec));
        let call: consolier_spec::Call =
            serde_json::from_value(json!({"exec": {"cmd": ["x"]}})).unwrap();
        let out = fetch_choices(&registry, &deck(), &call, &json!({}), &secret_redactor())
            .await
            .unwrap();
        assert_eq!(out, vec!["sshd.service", "CHOICESECRET99"]);
    }

    #[tokio::test]
    async fn fetch_choices_redacts_secrets_in_error_messages() {
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(FailingExec));
        let call: consolier_spec::Call =
            serde_json::from_value(json!({"exec": {"cmd": ["x"]}})).unwrap();
        let err = fetch_choices(&registry, &deck(), &call, &json!({}), &secret_redactor())
            .await
            .unwrap_err();
        assert_eq!(err, "lookup failed for •••");
    }
}
