//! The `kubernetes` connector against a real API server. The tests are ignored
//! unless asked for, and need the cluster of `scripts/test-cluster.sh`:
//!
//!   scripts/test-cluster.sh /tmp/cluster
//!   CONSOLIER_TEST_CLUSTER=/tmp/cluster \
//!     cargo test -p consolier-connectors --test kubernetes_cluster -- --ignored
//!
//! They cannot reach any other cluster: the file and the context in it are
//! both named explicitly.

#![cfg(feature = "kubernetes")]

use std::path::PathBuf;
use std::time::Duration;

use consolier_core::CallCtx;
use serde_json::{Value, json};

/// The connector's result for this call, made in the namespace `shop`.
async fn call(user: &str, mut payload: Value) -> Value {
    let dir = std::env::var_os("CONSOLIER_TEST_CLUSTER")
        .expect("CONSOLIER_TEST_CLUSTER must name the folder made by scripts/test-cluster.sh");
    let kubeconfig = PathBuf::from(dir).join(format!("{user}.yaml"));
    let mut connections = indexmap::IndexMap::new();
    connections.insert(
        "cluster".to_string(),
        consolier_spec::Connection::Kubernetes {
            context: Some("kind-consolier-test".into()),
            namespace: Some("shop".into()),
            kubeconfig: Some(kubeconfig.display().to_string()),
        },
    );
    let ctx = CallCtx {
        cancel: Default::default(),
        timeout: None,
        emit: None,
        connections,
        redact: Default::default(),
    };
    payload["conn"] = json!("cluster");
    let registry = consolier_connectors::builtin_registry();
    let connector = registry.get("kubernetes").unwrap();
    tokio::time::timeout(Duration::from_secs(20), connector.execute(payload, &ctx))
        .await
        .expect("the kubernetes call hung")
        .unwrap()
}

fn names(list: &Value) -> Vec<&str> {
    let items = list["items"].as_array().expect("a list");
    let names = items.iter().map(|i| i["metadata"]["name"].as_str());
    names.map(|name| name.expect("a name")).collect()
}

async fn pod_of(app: &str) -> String {
    let selector = format!("app={app}");
    let pods = call(
        "admin",
        json!({"op": "list", "kind": "Pod", "selector": selector}),
    )
    .await;
    names(&pods)[0].to_string()
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn list_has_only_the_chosen_namespace_and_label() {
    let web = json!({"op": "list", "kind": "Pod", "selector": "app=web"});
    let pods = call("admin", web).await;
    assert_eq!(pods["success"], true, "{pods}");
    assert_eq!(pods["count"], 2, "{pods}");
    // The other namespace has a pod with this label, named "not-ours".
    assert!(names(&pods).iter().all(|name| name.starts_with("web-")));
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn list_without_a_label_has_the_whole_namespace() {
    let pods = call("admin", json!({"op": "list", "kind": "Pod"})).await;
    assert_eq!(pods["count"], 4, "{pods}");
    assert!(names(&pods).contains(&"stuck"), "{pods}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn list_shows_why_a_pod_does_not_run() {
    let stuck = json!({"op": "list", "kind": "Pod", "selector": "app=stuck"});
    let pods = call("admin", stuck).await;
    let state = &pods["items"][0]["status"]["containerStatuses"][0]["state"];
    assert_eq!(state["waiting"]["reason"], "ErrImageNeverPull", "{pods}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn get_reads_one_deployment() {
    let web = json!({"op": "get", "api_version": "apps/v1", "kind": "Deployment", "name": "web"});
    let web = call("admin", web).await;
    assert_eq!(web["success"], true, "{web}");
    assert_eq!(web["object"]["status"]["readyReplicas"], 2, "{web}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn get_of_a_missing_deployment_names_it() {
    let gone = json!({"op": "get", "api_version": "apps/v1", "kind": "Deployment", "name": "gone"});
    let gone = call("admin", gone).await;
    assert_eq!(gone["success"], false, "{gone}");
    let error = gone["error"].as_str().unwrap();
    assert!(error.contains(r#""gone" not found"#), "{error}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn logs_of_a_healthy_pod_are_returned() {
    let logs = call("admin", json!({"op": "logs", "name": pod_of("web").await})).await;
    assert_eq!(logs["success"], true, "{logs}");
    assert_eq!(logs["stdout"], "ready to sell\n");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn logs_of_a_crashing_pod_show_its_last_words() {
    let name = pod_of("worker").await;
    let logs = call("admin", json!({"op": "logs", "name": name})).await;
    assert_eq!(logs["success"], true, "{logs}");
    assert_eq!(logs["stdout"], "no orders database\n");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn logs_of_a_pod_that_never_started_say_why() {
    let logs = call("admin", json!({"op": "logs", "name": "stuck"})).await;
    assert_eq!(logs["success"], false, "{logs}");
    let error = logs["error"].as_str().unwrap();
    assert!(error.contains("waiting to start"), "{error}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn command_in_a_pod_returns_its_output() {
    let cmd = json!(["sh", "-c", r#"echo '{"orders": 3}'; echo careful >&2"#]);
    let ran = call(
        "admin",
        json!({"op": "exec", "name": pod_of("web").await, "cmd": cmd}),
    )
    .await;
    assert_eq!(ran["success"], true, "{ran}");
    assert_eq!(ran["json"], json!({"orders": 3}));
    assert_eq!(ran["stderr"], "careful\n");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn failing_command_in_a_pod_is_a_failure() {
    let cmd = json!(["sh", "-c", "echo sold out; exit 3"]);
    let ran = call(
        "admin",
        json!({"op": "exec", "name": pod_of("web").await, "cmd": cmd}),
    )
    .await;
    assert_eq!(ran["success"], false, "{ran}");
    assert_eq!(ran["stdout"], "sold out\n");
    let error = ran["error"].as_str().unwrap();
    assert!(error.contains("exit code 3"), "{error}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn user_without_permission_is_told_so() {
    let pods = call("visitor", json!({"op": "list", "kind": "Pod"})).await;
    assert_eq!(pods["success"], false, "{pods}");
    let error = pods["error"].as_str().unwrap();
    assert!(error.contains("forbidden"), "{error}");
    assert!(error.contains("pods"), "{error}");
}

#[tokio::test]
#[ignore = "needs scripts/test-cluster.sh"]
async fn unknown_resource_type_is_named() {
    let shoes = json!({"op": "list", "api_version": "shop.example/v1", "kind": "Shoe"});
    let shoes = call("admin", shoes).await;
    assert_eq!(shoes["success"], false, "{shoes}");
    let error = shoes["error"].as_str().unwrap();
    assert!(error.contains("shop.example/v1/Shoe"), "{error}");
}
