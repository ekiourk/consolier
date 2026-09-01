use std::time::Instant;

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::{Connection, HttpCall};
use serde_json::{Value, json};

pub struct HttpConnector;

#[async_trait]
impl Connector for HttpConnector {
    fn kind(&self) -> &'static str {
        "http"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: HttpCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;

        let mut base_url = None;
        let mut conn_headers = indexmap::IndexMap::new();
        let mut ca_bundle = None;
        let mut bearer = None;
        if let Some(name) = &call.conn {
            match ctx.connections.get(name) {
                Some(Connection::Http {
                    base_url: b,
                    headers,
                    ca_bundle: ca,
                    bearer: t,
                }) => {
                    base_url = Some(b.clone());
                    conn_headers = headers.clone();
                    ca_bundle = ca.clone();
                    bearer = t.clone();
                }
                Some(_) => {
                    return Err(ConnectorError::Failed(format!(
                        "connection {name:?} is not http"
                    )));
                }
                None => {
                    return Err(ConnectorError::Failed(format!(
                        "unknown connection {name:?}"
                    )));
                }
            }
        }

        let mut builder = reqwest::Client::builder();
        if let Some(path) = &ca_bundle {
            let pem = std::fs::read(path)
                .map_err(|e| ConnectorError::Failed(format!("ca_bundle {path}: {e}")))?;
            let cert = reqwest::Certificate::from_pem(&pem)
                .map_err(|e| ConnectorError::Failed(format!("ca_bundle {path}: {e}")))?;
            builder = builder.add_root_certificate(cert);
        }
        if let Some(t) = call.timeout.map(|t| t.0).or(ctx.timeout) {
            builder = builder.timeout(t);
        }
        let client = builder
            .build()
            .map_err(|e| ConnectorError::Failed(e.to_string()))?;

        let url = match &base_url {
            Some(base) if !call.url.starts_with("http") => {
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    call.url.trim_start_matches('/')
                )
            }
            _ => call.url.clone(),
        };
        let method = reqwest::Method::from_bytes(call.method.to_uppercase().as_bytes())
            .map_err(|_| ConnectorError::Failed(format!("bad method {:?}", call.method)))?;

        let mut req = client.request(method, &url);
        for (k, v) in conn_headers.iter().chain(call.headers.iter()) {
            req = req.header(k, v);
        }
        if let Some(token) = &bearer {
            req = req.bearer_auth(token);
        }
        if let Some(body) = &call.body {
            req = match body {
                Value::String(s) => req.body(s.clone()),
                other => req.json(other),
            };
        }

        let started = Instant::now();
        let resp = tokio::select! {
            r = req.send() => r,
            _ = ctx.cancel.cancelled() => return Err(ConnectorError::Cancelled),
        };
        match resp {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let success = resp.status().is_success();
                let text = resp.text().await.unwrap_or_default();
                let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                Ok(json!({
                    "success": success,
                    "status": status,
                    "json": parsed,
                    "text": text,
                    "duration_ms": started.elapsed().as_millis() as u64,
                    "error": if success { Value::Null } else { Value::String(format!("{url} returned {status}")) },
                }))
            }
            Err(e) => Ok(json!({"success": false, "error": e.to_string()})),
        }
    }
}
