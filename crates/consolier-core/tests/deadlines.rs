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

/// Answers after the number of seconds given as the command, URL or plugin op.
struct AnswersAfter(&'static str);

#[async_trait::async_trait]
impl Connector for AnswersAfter {
    fn kind(&self) -> &'static str {
        self.0
    }
    async fn execute(&self, payload: Value, _: &CallCtx) -> Result<Value, ConnectorError> {
        let given = [&payload["cmd"][0], &payload["url"], &payload["op"]];
        let seconds = given.into_iter().find_map(Value::as_str).unwrap();
        let seconds = seconds.parse().unwrap();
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
    registry.register(Arc::new(AnswersAfter("plugin")));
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
async fn view_gets_the_other_sources_when_one_hangs() {
    let sources = json!({"a": {"exec": {"cmd": ["3600"]}}, "b": {"exec": {"cmd": ["1"]}}});
    let (values, elapsed) = view(sources).await;
    assert_eq!(
        (&values["b"]["stdout"], elapsed),
        (&json!("answer"), Duration::from_secs(30))
    );
}

/// This many `exec` sources that each answer after `seconds`.
fn exec_sources(count: usize, seconds: &str) -> Value {
    let source = json!({"exec": {"cmd": [seconds]}});
    (0..count)
        .map(|n| (format!("s{n}"), source.clone()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn answers(values: &Value) -> usize {
    let values = values.as_object().unwrap().values();
    values.filter(|v| v["stdout"] == "answer").count()
}

#[tokio::test(start_paused = true)]
async fn time_limits_of_hanging_sources_do_not_add_up() {
    let (_, elapsed) = view(exec_sources(3, "3600")).await;
    assert_eq!(elapsed, Duration::from_secs(30));
}

#[tokio::test(start_paused = true)]
async fn view_fetches_at_most_8_sources_at_a_time() {
    // Eight answer at 1 s; the ninth starts then.
    let (_, elapsed) = view(exec_sources(9, "1")).await;
    assert_eq!(elapsed, Duration::from_secs(2));
}

#[tokio::test(start_paused = true)]
async fn waiting_for_a_turn_does_not_count_towards_the_time_limit() {
    // The ninth starts at 20 s and answers at 40 s, past 30 s.
    let (values, elapsed) = view(exec_sources(9, "20")).await;
    assert_eq!((answers(&values), elapsed), (9, Duration::from_secs(40)));
}

#[tokio::test(start_paused = true)]
async fn plugin_sources_are_fetched_one_after_another() {
    // Sent together, the second would wait inside the plugin and time out.
    let source = json!({"plugin": {"plugin": "p", "connector": "c", "op": "20", "request": {}}});
    let (values, elapsed) = view(json!({"a": source, "b": source})).await;
    assert_eq!((answers(&values), elapsed), (2, Duration::from_secs(40)));
}

#[tokio::test(start_paused = true)]
async fn view_values_keep_the_order_of_the_sources() {
    let (deck, registry) = deck_and_registry();
    let view = serde_json::from_str(
        r#"{"name": "v", "layout": {"widget": {"type": "text", "from": "slow"}},
            "sources": {"slow": {"exec": {"cmd": ["3"]}}, "fast": {"exec": {"cmd": ["1"]}}}}"#,
    );
    let view = view.unwrap();
    let values = snapshot_view(&registry, &deck, &view, &json!({}), &Default::default()).await;
    assert_eq!(values.keys().collect::<Vec<_>>(), ["slow", "fast"]);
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
