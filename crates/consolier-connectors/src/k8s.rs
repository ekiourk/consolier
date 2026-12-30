use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::{Connection, K8sOp, KubernetesCall};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, AttachParams, DynamicObject, ListParams, LogParams};
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::core::GroupVersionKind;
use kube::{Client, Config};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::compat::FuturesAsyncReadCompatExt;

pub struct KubernetesConnector;

#[async_trait]
impl Connector for KubernetesConnector {
    fn kind(&self) -> &'static str {
        "kubernetes"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: KubernetesCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        let work = run(&call, ctx);
        let result = tokio::select! {
            r = work => r,
            _ = ctx.cancel.cancelled() => return Err(ConnectorError::Cancelled),
        };
        Ok(result.unwrap_or_else(|e| json!({"success": false, "error": e})))
    }
}

async fn client_for(call: &KubernetesCall, ctx: &CallCtx) -> Result<(Client, String), String> {
    let mut context = None;
    let mut namespace = None;
    let mut kubeconfig = None;
    if let Some(name) = &call.conn {
        match ctx.connections.get(name) {
            Some(Connection::Kubernetes {
                context: c,
                namespace: n,
                kubeconfig: k,
            }) => {
                context = c.clone();
                namespace = n.clone();
                kubeconfig = k.clone();
            }
            Some(_) => return Err(format!("connection {name:?} is not kubernetes")),
            None => return Err(format!("unknown connection {name:?}")),
        }
    }

    let options = KubeConfigOptions {
        context: context.clone(),
        ..Default::default()
    };
    let config = match &kubeconfig {
        Some(path) => {
            let kc = Kubeconfig::read_from(path)
                .map_err(|e| format!("kubeconfig {path}: {}", why(&e)))?;
            Config::from_custom_kubeconfig(kc, &options)
                .await
                .map_err(|e| why(&e))?
        }
        None if context.is_some() => Config::from_kubeconfig(&options)
            .await
            .map_err(|e| why(&e))?,
        None => Config::infer().await.map_err(|e| why(&e))?,
    };
    let default_ns = call
        .namespace
        .clone()
        .or(namespace)
        .unwrap_or_else(|| config.default_namespace.clone());
    let client = Client::try_from(config).map_err(|e| why(&e))?;
    Ok((client, default_ns))
}

/// The error with its causes. On its own, kube's "client error (Connect)" does
/// not say that the connection was refused.
fn why(error: &(dyn std::error::Error + 'static)) -> String {
    // The server's own words; the rest of this error repeats them.
    if let Some(kube::Error::Api(refusal)) = error.downcast_ref() {
        return refusal.message.clone();
    }
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        let more = error.to_string();
        if !text.contains(&more) {
            text = format!("{text}: {more}");
        }
        cause = error.source();
    }
    text
}

fn gvk_of(call: &KubernetesCall) -> Result<GroupVersionKind, String> {
    let kind = call.kind.clone().ok_or("kubernetes call needs `kind`")?;
    let api_version = call.api_version.clone().unwrap_or_else(|| "v1".into());
    let (group, version) = match api_version.split_once('/') {
        Some((g, v)) => (g.to_string(), v.to_string()),
        None => (String::new(), api_version),
    };
    Ok(GroupVersionKind {
        group,
        version,
        kind,
    })
}

/// Strip the noisiest metadata so results stay readable in tables/trees.
fn slim(mut obj: Value) -> Value {
    if let Some(meta) = obj.get_mut("metadata").and_then(Value::as_object_mut) {
        meta.remove("managedFields");
        meta.remove("annotations");
    }
    obj
}

/// Everything a stream delivers; bytes that are not UTF-8 become U+FFFD.
async fn read_all(stream: Option<impl AsyncRead + Unpin>) -> std::io::Result<String> {
    let mut raw = Vec::new();
    if let Some(mut stream) = stream {
        stream.read_to_end(&mut raw).await?;
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

async fn run(call: &KubernetesCall, ctx: &CallCtx) -> Result<Value, String> {
    let (client, ns) = client_for(call, ctx).await?;
    match call.op {
        K8sOp::Get | K8sOp::List => {
            let gvk = gvk_of(call)?;
            let (ar, caps) = kube::discovery::pinned_kind(&client, &gvk)
                .await
                .map_err(|e| {
                    format!(
                        "discovery for {}/{}: {}",
                        gvk.api_version(),
                        gvk.kind,
                        why(&e)
                    )
                })?;
            let api: Api<DynamicObject> = if caps.scope == kube::discovery::Scope::Cluster {
                Api::all_with(client, &ar)
            } else {
                Api::namespaced_with(client, &ns, &ar)
            };
            match call.op {
                K8sOp::Get => {
                    let name = call.name.as_deref().ok_or("get needs `name`")?;
                    let obj = api.get(name).await.map_err(|e| why(&e))?;
                    let v = slim(serde_json::to_value(&obj).map_err(|e| why(&e))?);
                    Ok(json!({"success": true, "object": v}))
                }
                _ => {
                    let mut lp = ListParams::default();
                    if let Some(sel) = &call.selector {
                        lp = lp.labels(sel);
                    }
                    let list = api.list(&lp).await.map_err(|e| why(&e))?;
                    let items: Vec<Value> = list
                        .items
                        .into_iter()
                        .map(|o| slim(serde_json::to_value(&o).unwrap_or(Value::Null)))
                        .collect();
                    Ok(json!({"success": true, "count": items.len(), "items": items}))
                }
            }
        }
        K8sOp::Logs => {
            let name = call.name.as_deref().ok_or("logs needs `name` (a pod)")?;
            let pods: Api<Pod> = Api::namespaced(client, &ns);
            let lp = LogParams {
                container: call.container.clone(),
                tail_lines: Some(500),
                ..Default::default()
            };
            // Not `pods.logs`, which fails on bytes that are not UTF-8.
            let stream = pods.log_stream(name, &lp).await.map_err(|e| why(&e))?;
            let text = read_all(Some(Box::pin(stream).compat()))
                .await
                .map_err(|e| why(&e))?;
            for line in text.lines() {
                ctx.emit_line(line);
            }
            Ok(json!({"success": true, "stdout": text}))
        }
        K8sOp::Exec => {
            let name = call.name.as_deref().ok_or("exec needs `name` (a pod)")?;
            if call.cmd.is_empty() {
                return Err("exec needs `cmd`".into());
            }
            let pods: Api<Pod> = Api::namespaced(client, &ns);
            let mut ap = AttachParams::default().stdout(true).stderr(true);
            if let Some(c) = &call.container {
                ap = ap.container(c.clone());
            }
            let mut attached = pods
                .exec(name, call.cmd.clone(), &ap)
                .await
                .map_err(|e| why(&e))?;
            // Read together: kube buffers little of each stream, and stops
            // delivering both when either one is full.
            let (stdout, stderr) =
                tokio::try_join!(read_all(attached.stdout()), read_all(attached.stderr()))
                    .map_err(|e| why(&e))?;
            let status = match attached.take_status() {
                Some(f) => f.await,
                None => None,
            };
            let ok = status
                .as_ref()
                .is_some_and(|s| s.status.as_deref() == Some("Success"));
            let error = match &status {
                _ if ok => None,
                Some(s) => s.message.clone(),
                // The output may be cut short, so this is never a success.
                None => Some(match attached.join().await {
                    Err(e) => format!("connection lost before the command finished: {e}"),
                    Ok(()) => "connection closed before the command finished".into(),
                }),
            };
            for line in stdout.lines().chain(stderr.lines()) {
                ctx.emit_line(line);
            }
            let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
            Ok(json!({
                "success": ok,
                "stdout": stdout,
                "stderr": stderr,
                "json": parsed,
                "status": status.and_then(|s| s.status),
                "error": error,
            }))
        }
        K8sOp::Watch => {
            Err("watch op lands in a later milestone; use `list` with a view refresh".into())
        }
    }
}
