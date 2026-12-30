//! The deck of `deck new --template kubernetes`. The ignored tests need the
//! cluster of `scripts/test-cluster.sh`, like those in
//! `crates/consolier-connectors/tests/kubernetes_cluster.rs`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use consolier_spec::{Deck, Widget};
use serde_json::{Value, json};

fn deck_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/kubernetes")
}

fn deck() -> Deck {
    let outcome = consolier::validate_deck(&deck_dir(), None).expect("deck loads");
    outcome.deck
}

/// What a source of the Service view makes of this answer from the cluster.
fn shown(source: &str, answer: Value) -> Value {
    let deck = deck();
    let view = consolier::find_view(&deck, "Service").expect("the view");
    let transform = view.sources[source].transform.as_ref().unwrap();
    consolier_expr::jq_eval(transform, &answer)
        .unwrap()
        .remove(0)
}

/// Whether the badge with this label is good for these sources.
fn badge(label: &str, sources: Value) -> bool {
    let deck = deck();
    let view = consolier::find_view(&deck, "Service").expect("the view");
    let mut nodes = vec![&view.layout];
    while let Some(node) = nodes.pop() {
        nodes.extend(&node.children);
        if let Some(Widget::Status {
            assert,
            label: Some(found),
            ..
        }) = &node.widget
            && found == label
        {
            return consolier_expr::jq_eval(assert, &sources).is_ok_and(|out| out == [json!(true)]);
        }
    }
    panic!("no badge named {label:?}");
}

fn pod(phase: &str, container: Value) -> Value {
    json!({
        "metadata": {"name": "web-1", "creationTimestamp": "2026-01-01T00:00:00Z"},
        "spec": {"nodeName": "node-1", "containers": [{"name": "web"}]},
        "status": {"phase": phase, "containerStatuses": [container]},
    })
}

fn healthy() -> Value {
    pod(
        "Running",
        json!({"ready": true, "restartCount": 0, "state": {"running": {}}}),
    )
}

fn crashing() -> Value {
    let state = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    pod(
        "Running",
        json!({"ready": false, "restartCount": 7, "state": state}),
    )
}

fn pods(items: Value) -> Value {
    shown("pods", json!({"success": true, "items": items}))
}

#[test]
fn deck_has_no_errors_or_warnings() {
    let outcome = consolier::validate_deck(&deck_dir(), None).expect("deck loads");
    let found: Vec<String> = outcome.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn built_in_files_are_the_ones_in_the_repository() {
    let entries = std::fs::read_dir(deck_dir()).unwrap();
    let mut files: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let built_in = consolier::templates::KUBERNETES.iter();
    let mut built_in: Vec<&str> = built_in.map(|(name, _)| *name).collect();
    built_in.sort();
    assert_eq!(built_in, files);
}

#[test]
fn healthy_pod_is_shown_as_running() {
    let pods = pods(json!([healthy()]));
    assert_eq!(pods[0]["state"], "Running");
    assert_eq!(pods[0]["ready"], "1/1");
    assert!(badge("pods", json!({"pods": pods})));
}

#[test]
fn crashing_pod_is_named_as_such() {
    let pods = pods(json!([healthy(), crashing()]));
    assert_eq!(pods[1]["state"], "CrashLoopBackOff");
    assert_eq!(pods[1]["restarts"], 7);
    assert!(!badge("pods", json!({"pods": pods})));
}

#[test]
fn pod_whose_image_is_missing_says_so() {
    let state = json!({"waiting": {"reason": "ErrImagePull"}});
    let stuck = json!({"ready": false, "restartCount": 0, "state": state});
    let pods = pods(json!([pod("Pending", stuck)]));
    assert_eq!(pods[0]["state"], "ErrImagePull");
    assert!(!badge("pods", json!({"pods": pods})));
}

#[test]
fn pod_that_found_no_machine_is_pending() {
    // It has no containers yet, so nothing says why.
    let mut waiting = pod("Pending", json!({}));
    waiting["status"]
        .as_object_mut()
        .unwrap()
        .remove("containerStatuses");
    let pods = pods(json!([waiting]));
    assert_eq!(pods[0]["state"], "Pending");
    assert_eq!(pods[0]["ready"], "0/1");
    assert!(!badge("pods", json!({"pods": pods})));
}

#[test]
fn finished_job_is_healthy() {
    let state = json!({"terminated": {"reason": "Completed"}});
    let done = json!({"ready": false, "restartCount": 0, "state": state});
    let pods = pods(json!([healthy(), pod("Succeeded", done)]));
    assert_eq!(pods[1]["state"], "Completed");
    assert!(badge("pods", json!({"pods": pods})));
}

#[test]
fn pod_being_replaced_is_not_a_problem() {
    let mut old = crashing();
    old["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
    let pods = pods(json!([healthy(), old]));
    assert_eq!(pods[1]["state"], "Terminating");
    assert!(badge("pods", json!({"pods": pods})));
}

#[test]
fn label_that_matches_no_pod_is_not_healthy() {
    assert!(!badge("pods", json!({"pods": pods(json!([]))})));
}

#[test]
fn unreadable_cluster_is_not_healthy() {
    let failed = json!({"success": false, "error": "Connection refused"});
    assert!(!badge("pods", json!({"pods": failed})));
    assert!(!badge("deployments", json!({"deployments": failed})));
}

#[test]
fn deployment_with_a_missing_copy_is_not_healthy() {
    let deployment = |ready: Value| {
        json!({"success": true, "items": [{
            "metadata": {"name": "web"},
            "spec": {"replicas": 2, "template": {"spec": {"containers": [{"image": "shop/web:3"}]}}},
            "status": ready,
        }]})
    };
    let all = shown(
        "deployments",
        deployment(json!({"updatedReplicas": 2, "readyReplicas": 2})),
    );
    assert!(badge("deployments", json!({"deployments": all})));
    // Kubernetes leaves the number out when it is zero.
    let none = shown("deployments", deployment(json!({"updatedReplicas": 2})));
    assert_eq!(none[0]["ready"], 0);
    assert!(!badge("deployments", json!({"deployments": none})));
}

/// A copy of the deck, made like a user makes it.
struct Copy(PathBuf);

impl Copy {
    fn new(name: &str) -> Copy {
        let id = std::process::id();
        let home = std::env::temp_dir().join(format!("consolier-k8s-deck-test-{id}-{name}"));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let copy = Copy(home);
        let made = copy.consolier(&["deck", "new", "mine", "--template", "kubernetes"]);
        assert!(made.status.success(), "{made:?}");
        copy
    }

    /// The same for the throwaway cluster, for the pods with this label.
    fn of_test_cluster(name: &str, selector: &str) -> Copy {
        let copy = Copy::new(name);
        let file = copy.0.join("mine/deck.yaml");
        let mut text = std::fs::read_to_string(&file).unwrap();
        for (from, to) in [
            ("my-cluster", "kind-consolier-test"),
            ("my-namespace", "shop"),
            ("app=my-app", selector),
        ] {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text = text.replace(from, to);
        }
        std::fs::write(file, text).unwrap();
        copy
    }

    fn consolier(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_consolier"));
        command
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("KUBECONFIG", self.0.join("no-such-file"))
            .env_remove("CONSOLIER_DECK")
            .stdin(Stdio::null());
        if let Some(dir) = std::env::var_os("CONSOLIER_TEST_CLUSTER") {
            command.env("KUBECONFIG", Path::new(&dir).join("admin.yaml"));
        }
        command.output().unwrap()
    }

    fn view(&self) -> Value {
        let out = self.consolier(&["view", "Service", "--deck", "mine"]);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn template_makes_a_valid_deck() {
    let copy = Copy::new("template");
    let checked = copy.consolier(&["validate", "--deck", "mine"]);
    assert!(checked.status.success(), "{checked:?}");
}

#[test]
#[ignore = "needs scripts/test-cluster.sh"]
fn view_shows_a_crashing_service() {
    let sources = Copy::of_test_cluster("view", "app=worker").view();
    assert_eq!(sources["pods"].as_array().unwrap().len(), 1, "{sources}");
    assert!(
        sources["pods"][0]["restarts"].as_u64().unwrap() > 0,
        "{sources}"
    );
    assert_eq!(sources["deployments"][0]["name"], "worker", "{sources}");
    assert!(
        sources["warnings"].to_string().contains("worker-"),
        "{sources}"
    );
}

#[test]
#[ignore = "needs scripts/test-cluster.sh"]
fn logs_procedure_finds_the_container_itself() {
    let copy = Copy::of_test_cluster("logs", "app=worker");
    let sources = copy.view();
    let pod = format!("pod={}", sources["pods"][0]["name"].as_str().unwrap());
    let out = copy.consolier(&["run", "logs", "--deck", "mine", "--param", &pod]);
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(shown.contains("no orders database"), "{shown}");
}

#[test]
#[ignore = "needs scripts/test-cluster.sh"]
fn restart_replaces_every_pod_and_waits_for_the_new_ones() {
    let copy = Copy::of_test_cluster("restart", "app=web");
    let running = |sources: &Value| -> Vec<String> {
        let pods = sources["pods"].as_array().unwrap().iter();
        pods.filter(|pod| pod["state"] == "Running")
            .map(|pod| pod["name"].as_str().unwrap().to_string())
            .collect()
    };
    let before = running(&copy.view());
    assert_eq!(before.len(), 2);

    let args = [
        "run",
        "restart",
        "--deck",
        "mine",
        "--param",
        "deployment=web",
    ];
    let out = copy.consolier(&args);
    assert!(out.status.success(), "{out:?}");

    let after = running(&copy.view());
    assert_eq!(after.len(), 2, "{after:?}");
    assert!(after.iter().all(|pod| !before.contains(pod)), "{after:?}");
}

#[test]
#[ignore = "needs scripts/test-cluster.sh"]
fn restart_of_an_unknown_deployment_fails() {
    let copy = Copy::of_test_cluster("unknown", "app=web");
    let args = [
        "run",
        "restart",
        "--deck",
        "mine",
        "--param",
        "deployment=gone",
    ];
    let out = copy.consolier(&args);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains(r#""gone" not found"#), "{out:?}");
}
