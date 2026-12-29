use std::time::Duration;

use consolier_spec::{Deck, View};
use futures_util::future::join_all;
use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::connector::{CallCtx, Registry};

/// The limit for a call that sets none.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Sources of one view fetched at the same time, so that a large view does
/// not flood the machine or a server with commands and connections.
const MAX_FETCHES: usize = 8;

/// Fetch every source of a view once, several at a time. Failures land in
/// the value (`{success: false, error}`), never abort the snapshot.
pub async fn snapshot_view(
    registry: &Registry,
    deck: &Deck,
    view: &View,
    profile: &Value,
    redact: &crate::secrets::Redactor,
) -> IndexMap<String, Value> {
    let mut out = snapshot_view_raw(registry, deck, view, profile, redact).await;
    for value in out.values_mut() {
        redact.redact_value(value);
    }
    out
}

/// Fetch every source once and keep the values RAW. The TUI needs the
/// real values for row actions, `$selected`, status asserts and
/// highlighting — it masks at draw time instead. `redact` is only used
/// for the connectors' call context (e.g. plugin stderr), never applied
/// to the returned values. Headless `consolier view` uses
/// [`snapshot_view`], which redacts.
pub async fn snapshot_view_raw(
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
    let turns = Semaphore::new(MAX_FETCHES);
    // A plugin answers one call at a time, and plugins start one at a time.
    // Calls sent together would use up their time limits waiting in line.
    let plugin_turn = Semaphore::new(1);
    let fetches = view.sources.iter().map(|(name, call)| {
        let turns = if call.plugin.is_some() { &plugin_turn } else { &turns };
        let ctx = &ctx;
        async move {
            let _turn = turns.acquire().await.expect("never closed");
            let value = run_source(registry, deck, call, ctx, redact).await;
            if let Some(err) = value.get("error").and_then(Value::as_str)
                && value.get("success") == Some(&Value::Bool(false))
            {
                tracing::warn!(target: "view", view = %view.name, source = %name, "{}", redact.redact_str(err));
            }
            (name.clone(), value)
        }
    });
    let out: IndexMap<String, Value> = join_all(fetches).await.into_iter().collect();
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

fn time_limit(call: &consolier_spec::Call) -> Duration {
    let net = call.net.as_ref().and_then(|c| c.timeout);
    let http = call.http.as_ref().and_then(|c| c.timeout);
    let set = call.timeout.or(net).or(http);
    set.map_or(DEFAULT_TIMEOUT, |t| t.0)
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
    let limit = time_limit(call);
    let call_ctx = CallCtx {
        cancel: CancellationToken::new(),
        timeout: Some(limit),
        emit: None,
        connections: deck.meta.connections.clone(),
        redact: redact.clone(),
    };
    // Most connectors do not look at the limit, so it is enforced here.
    let work = connector.execute(payload, &call_ctx);
    let result = match tokio::time::timeout(limit, work).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return json!({"success": false, "error": e.to_string()}),
        Err(_) => {
            return json!({"success": false, "error": format!("timed out after {limit:?}")});
        }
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

    struct SecretSourceExec;
    #[async_trait::async_trait]
    impl Connector for SecretSourceExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true, "stdout": "stage production\n"}))
        }
    }

    fn secret_view() -> consolier_spec::View {
        serde_json::from_value(json!({
            "name": "V",
            "sources": {"x": {"exec": {"cmd": ["x"]}}},
            "layout": {"widget": {"type": "text", "from": "x"}}
        }))
        .unwrap()
    }

    fn production_redactor() -> crate::secrets::Redactor {
        crate::secrets::Redactor::new(vec!["production".to_string()])
    }

    #[tokio::test]
    async fn snapshot_view_raw_keeps_source_values_unredacted_for_the_tui() {
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(SecretSourceExec));
        let out = super::snapshot_view_raw(
            &registry,
            &deck(),
            &secret_view(),
            &json!({}),
            &production_redactor(),
        )
        .await;
        assert_eq!(out["x"]["stdout"], "stage production\n");
    }

    #[tokio::test]
    async fn snapshot_view_still_redacts_source_values_for_headless_output() {
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(SecretSourceExec));
        let out = super::snapshot_view(
            &registry,
            &deck(),
            &secret_view(),
            &json!({}),
            &production_redactor(),
        )
        .await;
        assert_eq!(out["x"]["stdout"], "stage •••\n");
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
