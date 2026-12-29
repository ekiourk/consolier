//! A `timeout` limits everything a step or procedure does, not each call.
//! View sources and `choices_from` have a limit even when none is set.
//! The clock is simulated, so elapsed times are exact and nothing waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use consolier_core::{
    CallCtx, Connector, ConnectorError, Registry, Report, RunOptions, Verdict, fetch_choices,
    run_procedure, snapshot_view,
};
use serde_json::{Value, json};

/// Every call takes 400 ms, succeeds, and is never `ready`.
#[derive(Default)]
struct SlowCall {
    started: AtomicUsize,
}

#[async_trait::async_trait]
impl Connector for SlowCall {
    fn kind(&self) -> &'static str {
        "exec"
    }
    async fn execute(&self, _: Value, _: &CallCtx) -> Result<Value, ConnectorError> {
        self.started.fetch_add(1, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(400)).await;
        Ok(json!({"success": true, "ready": false}))
    }
}

struct Run {
    report: Report,
    calls: usize,
    elapsed: Duration,
}

/// Run a procedure with these steps, each with an `exec` call added.
async fn run(timeout: Option<&str>, steps: Value) -> Run {
    let mut steps = steps;
    for step in steps.as_array_mut().unwrap() {
        step["exec"] = json!({"cmd": ["check"]});
    }
    let procedure = json!({"name": "p", "timeout": timeout, "steps": steps});
    let deck = consolier_spec::Deck {
        root: "/dev/null".into(),
        meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
        sections: vec![],
    };
    let connector = Arc::new(SlowCall::default());
    let mut registry = Registry::default();
    registry.register(connector.clone());
    let options = RunOptions {
        profile: json!({}),
        params: json!({}),
        events: None,
        cancel: Default::default(),
        redact: Default::default(),
    };
    let started = tokio::time::Instant::now();
    let procedure = serde_json::from_value(procedure).unwrap();
    let report = run_procedure(&registry, &deck, &procedure, options).await;
    Run {
        report,
        calls: connector.started.load(Ordering::Relaxed),
        elapsed: started.elapsed(),
    }
}

#[tokio::test(start_paused = true)]
async fn step_timeout_covers_all_attempts_together() {
    // Attempts start at 0, 500 and 1000 ms; the third is cut off.
    let steps = json!([{"timeout": "1200ms", "until": ".ready",
                        "retry": {"attempts": 10, "every": "100ms"}}]);
    let run = run(None, steps).await;
    assert_eq!((run.calls, run.elapsed), (3, Duration::from_millis(1200)));
}

#[tokio::test(start_paused = true)]
async fn step_timeout_ends_the_wait_between_attempts() {
    let steps = json!([{"timeout": "1s", "until": ".ready",
                        "retry": {"attempts": 2, "every": "1h"}}]);
    let run = run(None, steps).await;
    assert_eq!((run.calls, run.elapsed), (1, Duration::from_secs(1)));
}

#[tokio::test(start_paused = true)]
async fn step_timeout_covers_all_for_each_items_together() {
    let steps = json!([{"timeout": "1s", "for_each": "range(10)"}]);
    let run = run(None, steps).await;
    assert_eq!((run.calls, run.elapsed), (3, Duration::from_secs(1)));
}

#[tokio::test(start_paused = true)]
async fn procedure_timeout_covers_all_attempts_together() {
    let steps = json!([{"until": ".ready", "retry": {"attempts": 10, "every": "100ms"}}]);
    let run = run(Some("1200ms"), steps).await;
    assert_eq!((run.calls, run.elapsed), (3, Duration::from_millis(1200)));
}

#[tokio::test(start_paused = true)]
async fn no_call_starts_after_the_procedure_timeout() {
    let steps = json!([{"warn_only": true}, {}]);
    let run = run(Some("300ms"), steps).await;
    assert_eq!(
        (run.calls, run.report.steps[1].verdict),
        (1, Verdict::Error)
    );
}

#[tokio::test(start_paused = true)]
async fn timed_out_step_says_what_the_last_attempt_found() {
    let steps = json!([{"timeout": "1200ms", "until": ".ready",
                        "retry": {"attempts": 10, "every": "100ms"}}]);
    let run = run(None, steps).await;
    assert_eq!(
        run.report.steps[0].message.as_deref(),
        Some("timed out; until condition not met after 2 attempt(s)")
    );
}

#[tokio::test(start_paused = true)]
async fn all_attempts_run_when_there_is_no_timeout() {
    let steps = json!([{"until": ".ready", "retry": {"attempts": 3, "every": "100ms"}}]);
    let run = run(None, steps).await;
    assert_eq!((run.calls, run.report.verdict), (3, Verdict::Fail));
}

#[tokio::test(start_paused = true)]
async fn durations_too_long_for_the_clock_mean_no_limit() {
    let forever = "500000000000y";
    let run = run(Some(forever), json!([{"timeout": forever}])).await;
    assert_eq!(run.report.verdict, Verdict::Ok);
}

/// Answers after the number of seconds given as the command or URL.
struct AnswersAfter(&'static str);

#[async_trait::async_trait]
impl Connector for AnswersAfter {
    fn kind(&self) -> &'static str {
        self.0
    }
    async fn execute(&self, payload: Value, _: &CallCtx) -> Result<Value, ConnectorError> {
        let seconds = payload["cmd"][0].as_str().or(payload["url"].as_str());
        let seconds = seconds.unwrap().parse().unwrap();
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        Ok(json!({"success": true, "stdout": "answer"}))
    }
}

fn deck_and_registry() -> (consolier_spec::Deck, Registry) {
    let deck = consolier_spec::Deck {
        root: "/dev/null".into(),
        meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
        sections: vec![],
    };
    let mut registry = Registry::default();
    registry.register(Arc::new(AnswersAfter("exec")));
    registry.register(Arc::new(AnswersAfter("http")));
    (deck, registry)
}

/// Fetch a view with these sources; returns their values and the time taken.
async fn view(sources: Value) -> (Value, Duration) {
    let (deck, registry) = deck_and_registry();
    let view = json!({"name": "v", "sources": sources,
                      "layout": {"widget": {"type": "text", "from": "a"}}});
    let view = serde_json::from_value(view).unwrap();
    let started = tokio::time::Instant::now();
    let values = snapshot_view(&registry, &deck, &view, &json!({}), &Default::default()).await;
    (json!(values), started.elapsed())
}

fn timed_out_after(limit: &str) -> Value {
    json!({"success": false, "error": format!("timed out after {limit}")})
}

#[tokio::test(start_paused = true)]
async fn view_source_is_stopped_after_30_seconds() {
    let (values, elapsed) = view(json!({"a": {"exec": {"cmd": ["3600"]}}})).await;
    assert_eq!(
        (&values["a"], elapsed),
        (&timed_out_after("30s"), Duration::from_secs(30))
    );
}

#[tokio::test(start_paused = true)]
async fn view_still_gets_the_sources_after_one_that_hangs() {
    let sources = json!({"a": {"exec": {"cmd": ["3600"]}}, "b": {"exec": {"cmd": ["1"]}}});
    let (values, elapsed) = view(sources).await;
    assert_eq!(
        (&values["b"]["stdout"], elapsed),
        (&json!("answer"), Duration::from_secs(31))
    );
}

#[tokio::test(start_paused = true)]
async fn view_source_may_set_a_longer_timeout() {
    let sources = json!({"a": {"timeout": "60s", "exec": {"cmd": ["45"]}}});
    let (values, _) = view(sources).await;
    assert_eq!(values["a"]["stdout"], "answer");
}

#[tokio::test(start_paused = true)]
async fn view_source_may_set_a_shorter_timeout() {
    let sources = json!({"a": {"timeout": "2s", "exec": {"cmd": ["3600"]}}});
    let (values, _) = view(sources).await;
    assert_eq!(values["a"], timed_out_after("2s"));
}

#[tokio::test(start_paused = true)]
async fn http_source_may_take_as_long_as_its_own_timeout() {
    let sources = json!({"a": {"http": {"url": "45", "timeout": "60s"}}});
    let (values, _) = view(sources).await;
    assert_eq!(values["a"]["stdout"], "answer");
}

#[tokio::test(start_paused = true)]
async fn choices_are_stopped_after_30_seconds() {
    let (deck, registry) = deck_and_registry();
    let call = serde_json::from_value(json!({"exec": {"cmd": ["3600"]}})).unwrap();
    let choices = fetch_choices(&registry, &deck, &call, &json!({}), &Default::default()).await;
    assert_eq!(choices, Err("timed out after 30s".into()));
}
