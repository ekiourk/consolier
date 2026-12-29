//! A `timeout` limits everything a step or procedure does, not each call.
//! The clock is simulated, so elapsed times are exact and nothing waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use consolier_core::{
    CallCtx, Connector, ConnectorError, Registry, Report, RunOptions, Verdict, run_procedure,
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
