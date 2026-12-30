use std::time::{Duration, Instant};

use consolier_spec::{Deck, Procedure, Step};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::connector::{CallCtx, ConnectorError, Registry};
use crate::report::{Report, StepReport};

/// Step / procedure verdict, worst-of combining: Error > Fail > Warn > Ok; Skip
/// only survives when everything skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    Ok,
    Warn,
    Fail,
    Skip,
    Error,
}

impl Verdict {
    pub(crate) fn severity(self) -> u8 {
        match self {
            Verdict::Skip => 0,
            Verdict::Ok => 1,
            Verdict::Warn => 2,
            Verdict::Fail => 3,
            Verdict::Error => 4,
        }
    }
    pub fn combine(self, other: Verdict) -> Verdict {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
    /// warn_only turns a defect into an environment gap.
    fn downgraded(self, warn_only: bool) -> Verdict {
        match (self, warn_only) {
            (Verdict::Fail | Verdict::Error, true) => Verdict::Warn,
            (v, _) => v,
        }
    }
    pub fn is_bad(self) -> bool {
        matches!(self, Verdict::Fail | Verdict::Error)
    }
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Verdict::Ok => "OK",
            Verdict::Warn => "WARN",
            Verdict::Fail => "FAIL",
            Verdict::Skip => "SKIP",
            Verdict::Error => "ERROR",
        };
        f.pad(s)
    }
}

#[derive(Debug, Clone)]
pub enum RunEvent {
    StepStarted {
        index: usize,
        id: Option<String>,
    },
    Output {
        /// Index of the step that printed it. The line may arrive after that
        /// step has finished.
        step: usize,
        line: String,
    },
    /// Not sent for steps skipped because an earlier one failed, or after the
    /// first if something that the procedure requires is missing.
    StepFinished(StepReport),
    Finished {
        verdict: Verdict,
    },
}

pub struct RunOptions {
    /// Resolved profile (see `consolier_spec::resolve_profile`).
    pub profile: Value,
    /// Typed param values, already validated.
    pub params: Value,
    pub events: Option<tokio::sync::mpsc::UnboundedSender<RunEvent>>,
    pub cancel: CancellationToken,
    /// Secret values to scrub from output, results, and reports.
    pub redact: crate::secrets::Redactor,
}

fn send(events: &Option<tokio::sync::mpsc::UnboundedSender<RunEvent>>, ev: RunEvent) {
    if let Some(tx) = events {
        let _ = tx.send(ev);
    }
}

/// Why the procedure cannot run on this machine, if so, such as `needs the
/// command "smartctl", which was not found`.
pub fn unmet(registry: &Registry, procedure: &Procedure) -> Option<String> {
    let requires = procedure.requires.as_ref()?;
    let plugins = registry.get("plugin");
    let missing = crate::missing_requirements(
        &requires.commands,
        &requires.env,
        &requires.plugins,
        |name| plugins.as_ref().is_some_and(|p| p.has_plugin(name)),
    );
    (!missing.is_empty()).then(|| format!("needs {}", missing.join("; ")))
}

/// Announce a finished step and add it to the report.
fn finish(opts: &RunOptions, steps: &mut Vec<StepReport>, report: StepReport) {
    send(&opts.events, RunEvent::StepFinished(report.clone()));
    steps.push(report);
}

/// jq truthiness over the first output: null/false are falsy, no output is falsy.
fn truthy(outputs: &[Value]) -> bool {
    matches!(outputs.first(), Some(v) if !v.is_null() && *v != Value::Bool(false))
}

fn eval(expr: &str, input: &Value) -> Result<Vec<Value>, String> {
    consolier_expr::jq_eval(expr, input)
}

/// Render every templated string inside a call payload against the run context.
fn render_payload(value: &mut Value, ctx: &Value) -> Result<(), String> {
    match value {
        Value::String(s) => {
            if s.contains("{{") || s.contains("{%") {
                *s = consolier_expr::template_render(s, ctx)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter_mut().try_for_each(|i| render_payload(i, ctx)),
        Value::Object(map) => map.values_mut().try_for_each(|v| render_payload(v, ctx)),
        _ => Ok(()),
    }
}

/// The connector call of a step, as (kind, payload).
fn step_payload(step: &Step) -> Option<(&'static str, Value)> {
    macro_rules! first {
        ($($field:ident),*) => {
            $(if let Some(c) = &step.$field {
                return Some((stringify!($field), serde_json::to_value(c).expect("call serializes")));
            })*
        };
    }
    first!(exec, net, http, kubernetes, sql, grpc, plugin);
    None
}

/// Did the call succeed? Convention: connectors set `success: bool`; absent means true.
fn call_success(result: &Value) -> bool {
    result
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub async fn run_procedure(
    registry: &Registry,
    deck: &Deck,
    procedure: &Procedure,
    mut opts: RunOptions,
) -> Report {
    let started = Instant::now();
    tracing::info!(target: "run", procedure = %procedure.name, "started");
    // Secret-typed param values are redacted alongside `${...}` refs.
    opts.redact = opts.redact.with_secret_params(procedure, &opts.params);
    let mut ctx = json!({
        "params": opts.params,
        "steps": {},
        "profile": opts.profile,
        "env": std::env::vars().map(|(k, v)| (k, Value::String(v)))
            .collect::<serde_json::Map<String, Value>>(),
    });

    let mut steps: Vec<StepReport> = Vec::new();
    let mut verdict = Verdict::Skip;
    let mut abort: Option<String> = None;

    let deadline = procedure.timeout.and_then(|t| after(t.0));

    let why_not = unmet(registry, procedure);
    for (index, step) in procedure.steps.iter().enumerate() {
        let id = step.id.clone();
        if let Some(why) = &why_not {
            let report = StepReport::skipped(index, id, why);
            // Said once; the others are only in the report.
            match index {
                0 => finish(&opts, &mut steps, report),
                _ => steps.push(report),
            }
            continue;
        }
        if abort.is_some() || opts.cancel.is_cancelled() {
            steps.push(StepReport::skipped(
                index,
                id,
                "previous step failed or run cancelled",
            ));
            continue;
        }
        send(
            &opts.events,
            RunEvent::StepStarted {
                index,
                id: id.clone(),
            },
        );

        let step_started = Instant::now();
        let (mut v, message, result) =
            run_step(registry, deck, (index, step), &ctx, &opts, deadline).await;
        let message = message.map(|m| opts.redact.redact_str(&m));
        v = v.downgraded(step.warn_only);

        // The run context keeps the RAW result: later steps' templates and
        // asserts operate on real values. Redaction applies to the copy
        // that reaches the report (and to messages/streamed lines on the
        // way out), never to the values the run itself computes with —
        // a secret line that happens to be an ordinary word ("success")
        // must not be able to flip a later assert.
        if let (Some(id), Some(result)) = (&step.id, &result) {
            ctx["steps"][id] = result.clone();
        }
        let report_result = |r: Option<Value>| -> Value {
            let mut v = r.unwrap_or(Value::Null);
            opts.redact.redact_value(&mut v);
            v
        };

        // assert runs over the full context (after storing this step's result).
        if v != Verdict::Skip
            && !v.is_bad()
            && let Some(assert) = &step.assert
        {
            match eval(assert, &ctx) {
                Ok(out) if truthy(&out) => {}
                Ok(_) => {
                    // The rendered message can embed secret params/profile
                    // values from the context — redact like every other message.
                    let msg = step
                        .fail
                        .as_ref()
                        .map(|t| consolier_expr::template_render(t, &ctx).unwrap_or_else(|e| e))
                        .unwrap_or_else(|| format!("assert failed: {assert}"));
                    let msg = opts.redact.redact_str(&msg);
                    v = v.combine(Verdict::Fail).downgraded(step.warn_only);
                    let report = StepReport {
                        index,
                        id,
                        verdict: v,
                        message: Some(msg.clone()),
                        duration: step_started.elapsed(),
                        result: report_result(result),
                    };
                    finish(&opts, &mut steps, report);
                    verdict = verdict.combine(v);
                    if v.is_bad() {
                        abort = Some(msg);
                    }
                    continue;
                }
                Err(e) => {
                    v = Verdict::Error.downgraded(step.warn_only);
                    let msg = opts.redact.redact_str(&format!("assert error: {e}"));
                    let report = StepReport {
                        index,
                        id,
                        verdict: v,
                        message: Some(msg.clone()),
                        duration: step_started.elapsed(),
                        result: report_result(result),
                    };
                    finish(&opts, &mut steps, report);
                    verdict = verdict.combine(v);
                    if v.is_bad() {
                        abort = Some(msg);
                    }
                    continue;
                }
            }
        }

        if v.is_bad() || v == Verdict::Warn {
            let m = message.as_deref().unwrap_or("");
            tracing::warn!(target: "run", procedure = %procedure.name, step = index + 1, verdict = %v, "{m}");
        }
        let report = StepReport {
            index,
            id,
            verdict: v,
            message,
            duration: step_started.elapsed(),
            result: report_result(result),
        };
        finish(&opts, &mut steps, report);
        verdict = verdict.combine(v);
        if v.is_bad() {
            abort = Some("step failed".into());
        }
    }

    let final_verdict = verdict.downgraded(procedure.warn_only);
    tracing::info!(target: "run", procedure = %procedure.name, verdict = %final_verdict,
        secs = started.elapsed().as_secs_f64(), "finished");
    send(
        &opts.events,
        RunEvent::Finished {
            verdict: final_verdict,
        },
    );
    let mut params = ctx["params"].clone();
    opts.redact.redact_value(&mut params);
    Report {
        procedure: procedure.name.clone(),
        verdict: final_verdict,
        steps,
        duration: started.elapsed(),
        params,
    }
}

/// Run one step's call part (when / for_each / retry / until / transform).
/// Returns (verdict, message, stored result). Assert is handled by the caller.
async fn run_step(
    registry: &Registry,
    deck: &Deck,
    (index, step): (usize, &Step),
    ctx: &Value,
    opts: &RunOptions,
    procedure_deadline: Option<tokio::time::Instant>,
) -> (Verdict, Option<String>, Option<Value>) {
    // One limit for the whole step: every attempt, wait and `for_each` item.
    let step_deadline = step.timeout.and_then(|t| after(t.0));
    let deadline = [step_deadline, procedure_deadline]
        .into_iter()
        .flatten()
        .min();
    if let Some(when) = &step.when {
        match eval(when, ctx) {
            Ok(out) if !truthy(&out) => {
                return (
                    Verdict::Skip,
                    Some(format!("skipped: when {when}")),
                    Some(Value::Null),
                );
            }
            Ok(_) => {}
            Err(e) => return (Verdict::Error, Some(format!("when error: {e}")), None),
        }
    }

    let Some((kind, payload)) = step_payload(step) else {
        // Assert-only step; caller evaluates the assert.
        return (Verdict::Ok, None, None);
    };
    let Some(connector) = registry.get(kind) else {
        return (
            Verdict::Error,
            Some(format!(
                "connector {kind:?} not available (built: {:?})",
                registry.kinds()
            )),
            None,
        );
    };

    let items: Option<Vec<Value>> = match &step.for_each {
        None => None,
        Some(expr) => match eval(expr, ctx) {
            Ok(items) => Some(items),
            Err(e) => return (Verdict::Error, Some(format!("for_each error: {e}")), None),
        },
    };

    let mut call_ctx = CallCtx {
        cancel: opts.cancel.clone(),
        timeout: None, // set for each attempt
        emit: opts.events.as_ref().map(|tx| {
            let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let events = tx.clone();
            let redact = opts.redact.clone();
            tokio::spawn(async move {
                while let Some(line) = line_rx.recv().await {
                    let _ = events.send(RunEvent::Output {
                        step: index,
                        line: redact.redact_str(&line),
                    });
                }
            });
            line_tx
        }),
        connections: deck.meta.connections.clone(),
        redact: opts.redact.clone(),
    };

    let mut verdict = Verdict::Ok;
    let mut message = None;
    let result: Value;

    match items {
        None => {
            let (v, m, r) =
                run_call(&connector, step, &payload, ctx, &mut call_ctx, deadline).await;
            verdict = v;
            message = m;
            result = r;
        }
        Some(items) => {
            let mut collected = Vec::with_capacity(items.len());
            for item in items {
                if opts.cancel.is_cancelled() {
                    break;
                }
                let mut item_ctx = ctx.clone();
                item_ctx["item"] = item;
                let (v, m, r) = run_call(
                    &connector,
                    step,
                    &payload,
                    &item_ctx,
                    &mut call_ctx,
                    deadline,
                )
                .await;
                // The message explains the verdict, so it is from the same item.
                if message.is_none() || v.severity() > verdict.severity() {
                    message = m.or(message);
                }
                verdict = verdict.combine(v);
                collected.push(r);
            }
            result = Value::Array(collected);
        }
    }

    (verdict, message, Some(result))
}

/// This long from now; `None`, meaning never, if the clock cannot count so far.
fn after(duration: Duration) -> Option<tokio::time::Instant> {
    tokio::time::Instant::now().checked_add(duration)
}

fn time_left(deadline: Option<tokio::time::Instant>) -> Option<Duration> {
    deadline.map(|d| d.duration_since(tokio::time::Instant::now()))
}

/// The outcome when the deadline passes: what the last finished attempt
/// found, if there was one, says more than the timeout alone.
fn timed_out(last: Option<(Verdict, Option<String>, Value)>) -> (Verdict, Option<String>, Value) {
    let (message, result) = match last {
        Some((_, Some(found), result)) => (format!("timed out; {found}"), result),
        _ => ("timed out".into(), Value::Null),
    };
    (Verdict::Error, Some(message), result)
}

/// One call with its retries.
async fn run_call(
    connector: &std::sync::Arc<dyn crate::connector::Connector>,
    step: &Step,
    payload: &Value,
    ctx: &Value,
    call_ctx: &mut CallCtx,
    deadline: Option<tokio::time::Instant>,
) -> (Verdict, Option<String>, Value) {
    let mut payload = payload.clone();
    if let Err(e) = render_payload(&mut payload, ctx) {
        return (
            Verdict::Error,
            Some(format!("template error: {e}")),
            Value::Null,
        );
    }

    let attempts = step.retry.as_ref().map(|r| r.attempts.max(1)).unwrap_or(1);
    let every = step
        .retry
        .as_ref()
        .map(|r| r.every.0)
        .unwrap_or(Duration::ZERO);

    let mut last = None;

    for attempt in 1..=attempts {
        if call_ctx.cancel.is_cancelled() {
            return (Verdict::Error, Some("cancelled".into()), Value::Null);
        }
        call_ctx.timeout = time_left(deadline);
        if call_ctx.timeout.is_some_and(|left| left.is_zero()) {
            return timed_out(last);
        }
        tracing::debug!(target: "call", kind = %connector.kind(), attempt, "executing");
        let call_started = std::time::Instant::now();
        let fut = connector.execute(payload.clone(), call_ctx);
        let outcome = match deadline {
            Some(d) => match tokio::time::timeout_at(d, fut).await {
                Ok(r) => r,
                Err(_) => return timed_out(last),
            },
            None => fut.await,
        };

        let failed = match outcome {
            Ok(mut result) => {
                let ok = call_success(&result);
                tracing::debug!(target: "call", kind = %connector.kind(), ok,
                    ms = call_started.elapsed().as_millis() as u64, "returned");
                // A failed call keeps its own error; transform only shapes successes.
                if let Some(t) = &step.transform
                    && ok
                {
                    match eval(t, &result) {
                        Ok(mut out) => {
                            result = if out.len() == 1 {
                                out.remove(0)
                            } else {
                                Value::Array(out)
                            };
                        }
                        Err(e) => {
                            return (
                                Verdict::Error,
                                Some(format!("transform error: {e}")),
                                result,
                            );
                        }
                    }
                }
                if let Some(until) = &step.until {
                    match eval(until, &result) {
                        Ok(out) if truthy(&out) => return (Verdict::Ok, None, result),
                        Ok(_) => (
                            Verdict::Fail,
                            Some(format!(
                                "until condition not met after {attempt} attempt(s)"
                            )),
                            result,
                        ),
                        Err(e) => {
                            return (Verdict::Error, Some(format!("until error: {e}")), result);
                        }
                    }
                } else if ok {
                    return (Verdict::Ok, None, result);
                } else {
                    let msg = result
                        .get("error")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| "call reported failure".into());
                    (Verdict::Fail, Some(msg), result)
                }
            }
            Err(ConnectorError::Cancelled) => {
                return (Verdict::Error, Some("cancelled".into()), Value::Null);
            }
            Err(e) => (Verdict::Error, Some(e.to_string()), Value::Null),
        };

        if attempt == attempts {
            return failed;
        }
        last = Some(failed);
        // Waking at the deadline is enough: the next round then times out.
        let wait = time_left(deadline).map_or(every, |left| left.min(every));
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = call_ctx.cancel.cancelled() => {
                return (Verdict::Error, Some("cancelled".into()), Value::Null);
            }
        }
    }
    unreachable!("the last attempt returns")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector::{Connector, ConnectorError};
    use crate::secrets::Redactor;

    struct OkExec;

    #[async_trait::async_trait]
    impl Connector for OkExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true, "exit_code": 0, "stdout": "hello\n"}))
        }
    }

    fn deck() -> Deck {
        Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
            sections: vec![],
        }
    }

    /// Run a two-step procedure whose assert always fails with `fail`,
    /// holding a secret-typed param and a profile secret.
    async fn run_assert_fail(fail: &str) -> Report {
        let procedure: Procedure = serde_json::from_value(json!({
            "name": "guarded",
            "doc": "always fails its assert",
            "params": [
                {"name": "token", "type": "secret", "required": true, "doc": "the token"}
            ],
            "steps": [
                {"id": "x", "exec": {"cmd": ["true"]}},
                {"assert": ".steps.x.success == false", "fail": fail}
            ]
        }))
        .unwrap();
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(OkExec));
        run_procedure(
            &registry,
            &deck(),
            &procedure,
            RunOptions {
                profile: json!({"api_key": "PROFILESECRET99"}),
                params: json!({"token": "PARAMSECRET99"}),
                events: None,
                cancel: CancellationToken::new(),
                redact: Redactor::new(vec!["PROFILESECRET99".to_string()]),
            },
        )
        .await
    }

    #[tokio::test]
    async fn assert_fail_message_redacts_secret_typed_params() {
        let report = run_assert_fail("token was {{ params.token }}").await;
        assert_eq!(report.steps[1].verdict, Verdict::Fail);
        assert_eq!(
            report.steps[1].message.as_deref(),
            Some("token was •••"),
            "the rendered fail message must not carry the secret param value"
        );
    }

    #[tokio::test]
    async fn assert_fail_message_redacts_profile_secrets() {
        let report = run_assert_fail("key was {{ profile.api_key }}").await;
        assert_eq!(
            report.steps[1].message.as_deref(),
            Some("key was •••"),
            "the rendered fail message must not carry profile secret values"
        );
    }

    struct StatusExec;

    #[async_trait::async_trait]
    impl Connector for StatusExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true, "exit_code": 0, "stdout": "status: success\n"}))
        }
    }

    struct RedactProbeExec;

    #[async_trait::async_trait]
    impl Connector for RedactProbeExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, c: &CallCtx) -> Result<Value, ConnectorError> {
            // Report only whether the call context's redactor knows the
            // secret param — the runner's own result redaction must not
            // be able to fake this either way.
            let probe = if c.redact.redact_str("PARAMSECRET99") == "•••" {
                "known"
            } else {
                "missing"
            };
            Ok(json!({"success": true, "probe": probe}))
        }
    }

    fn run_with_connector(
        connector: std::sync::Arc<dyn Connector>,
        procedure: Procedure,
        params: Value,
        redact: Redactor,
    ) -> impl std::future::Future<Output = Report> {
        let mut registry = Registry::default();
        registry.register(connector);
        let deck = deck();
        async move {
            run_procedure(
                &registry,
                &deck,
                &procedure,
                RunOptions {
                    profile: json!({}),
                    params,
                    events: None,
                    cancel: CancellationToken::new(),
                    redact,
                },
            )
            .await
        }
    }

    #[tokio::test]
    async fn step_results_stay_raw_for_later_steps_but_are_redacted_in_the_report() {
        // The redactor's secret file has a line reading "success" (an
        // ordinary word). Raw step results must stay visible to later
        // asserts/templates in the run context; only the report copy —
        // the durable, displayed one — is redacted.
        let procedure: Procedure = serde_json::from_value(json!({
            "name": "check-status",
            "doc": "status must read success",
            "steps": [
                {"id": "x", "exec": {"cmd": ["status"]}},
                {"assert": ".steps.x.stdout | test(\"success\")", "fail": "not successful"}
            ]
        }))
        .unwrap();
        let redact = Redactor::new(vec![
            "credential-line-one\nsuccess\ncredential-line-three".to_string(),
        ]);
        let report = run_with_connector(
            std::sync::Arc::new(StatusExec),
            procedure,
            json!({}),
            redact,
        )
        .await;
        assert_eq!(
            report.verdict,
            Verdict::Ok,
            "the assert must see the raw stdout, got steps: {:?}",
            report
                .steps
                .iter()
                .map(|s| s.message.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(report.steps[0].result["stdout"], "status: •••\n");
    }

    #[tokio::test]
    async fn connector_context_carries_the_runs_redactor_including_secret_params() {
        let procedure: Procedure = serde_json::from_value(json!({
            "name": "probe",
            "doc": "probe the call context redactor",
            "params": [
                {"name": "token", "type": "secret", "required": true, "doc": "the token"}
            ],
            "steps": [
                {"id": "x", "exec": {"cmd": ["probe"]}}
            ]
        }))
        .unwrap();
        let report = run_with_connector(
            std::sync::Arc::new(RedactProbeExec),
            procedure,
            json!({"token": "PARAMSECRET99"}),
            Redactor::default(),
        )
        .await;
        assert_eq!(report.steps[0].result["probe"], "known");
    }

    /// Two steps after what the procedure requires.
    async fn run_requiring(requires: Value) -> (Report, Vec<RunEvent>) {
        let procedure: Procedure = serde_json::from_value(json!({
            "name": "p",
            "requires": requires,
            "steps": [{"exec": {"cmd": ["true"]}}, {"exec": {"cmd": ["true"]}}]
        }))
        .unwrap();
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(OkExec));
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let opts = RunOptions {
            profile: json!({}),
            params: json!({}),
            events: Some(events),
            cancel: CancellationToken::new(),
            redact: Redactor::default(),
        };
        let report = run_procedure(&registry, &deck(), &procedure, opts).await;
        let events = std::iter::from_fn(|| received.try_recv().ok()).collect();
        (report, events)
    }

    #[tokio::test]
    async fn procedure_that_misses_something_is_skipped_and_says_why() {
        let requires = json!({"commands": ["/nonexistent/tool"], "plugins": ["echo"]});
        let (report, events) = run_requiring(requires).await;
        assert_eq!(report.verdict, Verdict::Skip);
        let why = "needs the command \"/nonexistent/tool\", which was not found; \
                   the plugin \"echo\", which is not installed (`consolier plugin install echo`)";
        let steps: Vec<_> = report.steps.iter().collect();
        assert_eq!(steps.len(), 2);
        for step in steps {
            assert_eq!(
                (step.verdict, step.message.as_deref()),
                (Verdict::Skip, Some(why))
            );
        }
        let started = |event: &RunEvent| matches!(event, RunEvent::StepStarted { .. });
        assert!(!events.iter().any(started), "{events:?}");
        // The command line prints the reason from this one, once.
        let finished = |event: &&RunEvent| matches!(event, RunEvent::StepFinished(_));
        assert_eq!(events.iter().filter(finished).count(), 1);
        let end = RunEvent::Finished {
            verdict: Verdict::Skip,
        };
        assert_eq!(format!("{:?}", events.last().unwrap()), format!("{end:?}"));
    }

    #[tokio::test]
    async fn procedure_with_all_it_requires_runs() {
        let tool = std::env::current_exe().unwrap();
        let (report, _) = run_requiring(json!({"commands": [tool]})).await;
        assert_eq!(report.verdict, Verdict::Ok);
    }

    /// Fails for the item 1, and cannot run for the item 2.
    struct PickyExec;

    #[async_trait::async_trait]
    impl Connector for PickyExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            match p["cmd"][0].as_str() {
                Some("1") => Ok(json!({"success": false, "error": "one is bad"})),
                Some("2") => Err(ConnectorError::Failed("two is missing".into())),
                _ => Ok(json!({"success": true})),
            }
        }
    }

    #[tokio::test]
    async fn message_of_a_loop_is_from_the_item_that_gave_the_verdict() {
        let run = async |items: Value| {
            let procedure = json!({
                "name": "p",
                "steps": [{"for_each": format!("{items}[]"), "exec": {"cmd": ["{{ item }}"]}}]
            });
            let procedure = serde_json::from_value(procedure).unwrap();
            let exec = std::sync::Arc::new(PickyExec);
            let report = run_with_connector(exec, procedure, json!({}), Redactor::default()).await;
            (report.verdict, report.steps[0].message.clone().unwrap())
        };
        for items in [json!([0, 1, 2]), json!([2, 1])] {
            let (verdict, message) = run(items).await;
            assert_eq!(verdict, Verdict::Error);
            assert!(message.contains("two is missing"), "{message}");
        }
        assert_eq!(run(json!([1, 0])).await.0, Verdict::Fail);
    }
}
