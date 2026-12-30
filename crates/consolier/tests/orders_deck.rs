//! The story at the top of the README: orders are slow, the worker is stuck,
//! and a restart fixes it. `decks/orders` plays it with made-up data.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::SystemTime;

use consolier_spec::{Deck, View};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn deck() -> Deck {
    let outcome = consolier::validate_deck(&repo().join("decks/orders"), None);
    outcome.expect("deck loads").deck
}

/// The made-up shop, with its own place to remember the last restart.
struct Shop(PathBuf);

impl Shop {
    fn new(name: &str) -> Shop {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("consolier-orders-test-{id}-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Shop(dir)
    }

    fn restarted(name: &str, seconds_ago: u64) -> Shop {
        let shop = Shop::new(name);
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let file = shop.0.join("consolier-orders-restarted");
        std::fs::write(file, (now - seconds_ago).to_string()).unwrap();
        shop
    }

    fn consolier(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(args)
            .arg("--deck")
            .arg(repo().join("decks/orders"))
            .env("HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn view(&self) -> Value {
        let out = self.consolier(&["view", "Orders"]);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
    }

    /// The name of the pod that does the work, from what the view shows.
    fn worker(&self) -> Value {
        let view = self.view();
        let pods = view["pods"].as_array().expect("pods").iter();
        let mut workers = pods.filter(|p| p["name"].as_str().unwrap().contains("worker"));
        workers.next().expect("a worker").clone()
    }
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The label of every status in the view, and whether it is good.
fn statuses(sources: &Value) -> Vec<(String, bool)> {
    fn collect(node: &Value, sources: &Value, found: &mut Vec<(String, bool)>) {
        let widget = &node["widget"];
        if widget["type"] == "status" {
            let assert = widget["assert"].as_str().unwrap();
            let good = consolier_expr::jq_eval(assert, sources) == Ok(vec![json!(true)]);
            found.push((widget["label"].as_str().unwrap().to_string(), good));
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect(child, sources, found);
        }
    }
    let deck = deck();
    let layout = json!(consolier::find_view(&deck, "Orders").unwrap().layout);
    let mut found = Vec::new();
    collect(&layout, sources, &mut found);
    found
}

fn all(good: bool) -> Vec<(String, bool)> {
    ["orders are fast", "queue is short", "all pods are ready"]
        .map(|label| (label.to_string(), good))
        .to_vec()
}

#[test]
fn orders_deck_has_no_errors_or_warnings() {
    let outcome = consolier::validate_deck(&repo().join("decks/orders"), None).unwrap();
    let found: Vec<String> = outcome.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn story_starts_with_slow_orders() {
    let sources = Shop::new("start").view();
    assert_eq!(statuses(&sources), all(false), "{sources}");
}

#[test]
fn logs_of_the_worker_show_the_cause() {
    let shop = Shop::new("logs");
    let pod = format!("pod={}", shop.worker()["name"].as_str().unwrap());
    let out = shop.consolier(&["run", "logs", "--param", &pod]);
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("lost the connection"), "{out:?}");
}

#[test]
fn restart_gives_a_new_worker_that_is_ready() {
    let shop = Shop::new("restart");
    let before = shop.worker();
    let out = shop.consolier(&["run", "restart-worker"]);
    assert!(out.status.success(), "{out:?}");
    let after = shop.worker();
    assert_eq!(
        (&before["ready"], &after["ready"]),
        (&json!(false), &json!(true))
    );
    assert_ne!(before["name"], after["name"]);
}

#[test]
fn orders_are_fast_again_a_minute_after_the_restart() {
    let sources = Shop::restarted("recovered", 60).view();
    assert_eq!(statuses(&sources), all(true), "{sources}");
}

#[test]
fn story_can_be_played_again_later() {
    let sources = Shop::restarted("again", 15 * 60).view();
    assert_eq!(statuses(&sources), all(false), "{sources}");
}

/// The view in the README's first YAML example.
fn readme_view() -> View {
    let readme = std::fs::read_to_string(repo().join("README.md")).unwrap();
    let start = readme.split_once("```yaml\n").expect("a YAML example").1;
    let shown = start.split_once("```").unwrap().0;
    let files = [
        ("deck.yaml", "name: readme\nspec_version: 0\n"),
        ("s.yaml", shown),
    ];
    let mut deck = consolier_spec::deck_from_files("readme", &files).expect("the example loads");
    deck.sections.remove(0).section.views.remove(0)
}

#[test]
fn readme_shows_the_view_of_this_deck() {
    let shown = readme_view();
    let deck = deck();
    let view = consolier::find_view(&deck, "Orders").unwrap();
    assert_eq!(json!(shown.layout), json!(view.layout));
    assert_eq!(json!(shown.actions), json!(view.actions));
    let names = |view: &View| view.sources.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&shown), names(view));
}

/// What the systems in the README's example would answer: a pod that is ready
/// and one that has not started, a metric, and a count.
#[test]
fn readme_reads_the_answers_of_real_systems() {
    let view = readme_view();
    let read = |source: &str, answer: Value| {
        let transform = view.sources[source].transform.as_ref().unwrap();
        consolier_expr::jq_eval(transform, &answer).unwrap()
    };
    let pods = json!({"items": [
        {"metadata": {"name": "api"}, "status": {"startTime": "2026-12-30T10:00:00Z",
            "conditions": [{"type": "Ready", "status": "True"}]}},
        {"metadata": {"name": "worker"}, "status": {}},
    ]});
    let wanted = json!([
        {"name": "api", "ready": true, "started": "2026-12-30T10:00:00Z"},
        {"name": "worker", "ready": false, "started": null},
    ]);
    assert_eq!(read("pods", pods), [wanted]);
    let metric = json!({"json": {"data": {"result": [{"value": [1798632000.5, "2140"]}]}}});
    assert_eq!(read("response_time", metric), [json!(2140)]);
    assert_eq!(
        read("waiting", json!({"rows": [{"n": 2403}]})),
        [json!(2403)]
    );
}
