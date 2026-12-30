//! What the run screen shows for finished procedures.

use std::time::Duration;

use consolier_core::{Redactor, Report, RunEvent, StepReport, Verdict};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use serde_json::{Value, json};

use super::run::RunScreen;
use super::snapshot_tests::render;

/// A run that finished with one report per step.
pub(super) struct Run {
    pub(super) screen: RunScreen,
}

/// Verdict, message and result of one step.
pub(super) type Outcome<'a> = (Verdict, Option<&'a str>, Value);

pub(super) fn ok(result: Value) -> Outcome<'static> {
    (Verdict::Ok, None, result)
}

impl Run {
    /// Steps get the printed `lines` (step index and text), then finish.
    pub(super) fn new(
        steps: Value,
        output: Value,
        lines: &[(usize, &str)],
        outcomes: &[Outcome],
    ) -> Run {
        Self::masking(&[], steps, output, lines, outcomes)
    }

    pub(super) fn masking(
        secrets: &[&str],
        steps: Value,
        output: Value,
        lines: &[(usize, &str)],
        outcomes: &[Outcome],
    ) -> Run {
        let procedure = json!({"name": "check", "steps": steps, "output": output});
        let procedure: consolier_spec::Procedure = serde_json::from_value(procedure).unwrap();
        let redact = Redactor::new(secrets.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let mut screen = RunScreen::new(&procedure, json!({}), &redact);
        for (step, line) in lines {
            screen.on_run_event(RunEvent::Output {
                step: *step,
                line: line.to_string(),
            });
        }
        let reports = outcomes.iter().zip(&procedure.steps).enumerate();
        let steps: Vec<StepReport> = reports
            .map(|(index, ((verdict, message, result), step))| StepReport {
                index,
                id: step.id.clone(),
                verdict: *verdict,
                message: message.map(String::from),
                duration: Duration::from_millis(2),
                result: result.clone(),
            })
            .collect();
        let verdicts = steps.iter().map(|s| s.verdict);
        let bad = verdicts.into_iter().find(|v| v.is_bad());
        screen.on_done(Report {
            procedure: "check".into(),
            verdict: bad.unwrap_or(match outcomes.iter().all(|o| o.0 == Verdict::Skip) {
                true => Verdict::Skip,
                false => Verdict::Ok,
            }),
            steps,
            duration: Duration::from_millis(10),
            params: json!({}),
        });
        Run { screen }
    }

    pub(super) fn press(mut self, keys: &[KeyCode]) -> Run {
        for key in keys {
            let _ = self.screen.on_key(KeyEvent::from(*key));
            // As in the event loop, every key is followed by a redraw.
            self.shown();
        }
        self
    }

    pub(super) fn shown(&mut self) -> String {
        render(100, 16, |f| self.screen.render(f))
    }
}

#[track_caller]
pub(super) fn assert_shows(run: &mut Run, wanted: &[&str]) {
    let shown = run.shown();
    for text in wanted {
        assert!(shown.contains(text), "{text:?} is missing:\n{shown}");
    }
}

fn http_step() -> Value {
    json!([{"id": "models", "http": {"url": "http://host/models"}}])
}

fn models() -> Value {
    json!({"success": true, "status": 200, "json": {"data": [
        {"id": "small", "status": {"value": "ready"}},
        {"id": "large", "status": {"value": "loading"}},
    ]}})
}

const MODELS_TABLE: &str = "models | [.json.data[] | {id, state: .status.value}]";

#[test]
fn declared_table_is_shown_for_an_http_step() {
    let output = json!([{"widget": "table", "from": MODELS_TABLE}]);
    let mut run = Run::new(http_step(), output, &[], &[ok(models())]);
    insta::assert_snapshot!("run_output_table_100x16", run.shown());
}

#[test]
fn result_is_shown_for_a_step_that_prints_nothing() {
    let steps = json!([{"net": {"op": "dns", "target": "example.com"}}]);
    let result = json!({"success": true, "addresses": ["192.0.2.1", "192.0.2.2"]});
    let mut run = Run::new(steps, json!([]), &[], &[ok(result)]);
    insta::assert_snapshot!("run_result_100x16", run.shown());
}

#[test]
fn raw_output_can_be_shown_instead_of_the_declared_output() {
    let steps = json!([{"id": "doctor", "exec": {"cmd": ["doctor"]}}]);
    let output = json!([{"widget": "table", "from": "doctor | .json"}]);
    let result = json!({"success": true, "exit_code": 0, "json": [{"check": "disk"}]});
    let lines = [(0, r#"[{"check": "disk"}]"#)];
    let run = Run::new(steps, output, &lines, &[ok(result)]);
    let mut run = run.press(&[KeyCode::Char('o')]);
    assert_shows(&mut run, &["output (1 lines)", r#"[{"check": "disk"}]"#]);
}

#[test]
fn selecting_a_step_shows_only_what_it_printed() {
    let step = |id| json!({"id": id, "exec": {"cmd": ["x"]}});
    let steps = json!([step("one"), step("two")]);
    // The second step's line arrives before the first step's last line.
    let lines = [(0, "first"), (1, "second"), (0, "late")];
    let done = ok(json!({"success": true, "exit_code": 0}));
    let run = Run::new(steps, json!([]), &lines, &[done.clone(), done]);
    let mut run = run.press(&[KeyCode::Right]);
    assert_shows(&mut run, &["one: output (2 lines)", "first", "late"]);
    assert!(!run.shown().contains("second"));
}

#[test]
fn failed_run_starts_at_the_step_that_failed() {
    let steps = json!([
        {"id": "models", "http": {"url": "http://host/models"}},
        {"assert": ".steps.models.json.ready"},
        {"id": "later", "exec": {"cmd": ["x"]}},
    ]);
    let outcomes = [
        ok(models()),
        (Verdict::Fail, Some("the model is not ready"), Value::Null),
        (Verdict::Skip, Some("previous step failed"), Value::Null),
    ];
    let output = json!([{"widget": "table", "from": MODELS_TABLE}]);
    let mut run = Run::new(steps, output, &[], &outcomes);
    assert_shows(&mut run, &["│the model is not ready"]);
}

#[test]
fn output_of_a_skipped_step_says_so() {
    let steps = json!([{"id": "apt", "exec": {"cmd": ["apt"]}, "when": "false"}]);
    let output = json!([{"widget": "log", "from": "apt"}]);
    let skipped = (Verdict::Skip, Some("skipped: when false"), Value::Null);
    let mut run = Run::new(steps, output, &[], &[skipped]);
    assert_shows(&mut run, &["step \"apt\" was skipped"]);
}

/// What the only output panel says instead of showing data.
fn panel_message(widget: &str, from: &str) -> String {
    let output = json!([{"widget": widget, "from": from}]);
    Run::new(http_step(), output, &[], &[ok(models())]).shown()
}

#[test]
fn jq_error_is_shown() {
    let shown = panel_message("table", "models | .json.data | keys | .[0].x");
    assert!(shown.contains("jq error: "), "{shown}");
}

#[test]
fn missing_data_is_explained() {
    let shown = panel_message("table", "models | .json.nothing");
    assert!(shown.contains("returned nothing"), "{shown}");
}

#[test]
fn empty_table_is_explained() {
    let shown = panel_message("table", "models | []");
    assert!(shown.contains("models | [] is empty"), "{shown}");
}

#[test]
fn widget_that_needs_a_history_is_explained() {
    let shown = panel_message("chart", "models");
    assert!(
        shown.contains("widget \"chart\" cannot be shown"),
        "{shown}"
    );
}

#[test]
fn long_output_can_be_scrolled() {
    let text: Vec<String> = (1..=50).map(|n| format!("line {n:02}")).collect();
    let result = json!({"success": true, "stdout": text.join("\n")});
    let steps = json!([{"id": "logs", "exec": {"cmd": ["x"]}}]);
    let output = json!([{"widget": "log", "from": "logs"}]);
    let mut run = Run::new(steps, output, &[], &[ok(result)]);
    assert_shows(&mut run, &["line 50"]);
    let mut run = run.press(&[KeyCode::Char('g')]);
    assert_shows(&mut run, &["line 01"]);
}

#[test]
fn tab_moves_the_scroll_keys_to_the_next_panel() {
    let text: Vec<String> = (1..=50).map(|n| format!("line {n:02}")).collect();
    let steps = json!([{"id": "logs", "exec": {"cmd": ["x"]}}]);
    let result = json!({"success": true, "json": [{"a": 1}], "stdout": text.join("\n")});
    let output = json!([
        {"widget": "table", "from": "logs | .json"},
        {"widget": "log", "from": "logs"},
    ]);
    let run = Run::new(steps, output, &[], &[ok(result)]);
    let mut run = run.press(&[KeyCode::Tab, KeyCode::Char('g')]);
    assert_shows(&mut run, &["line 01"]);
}

#[test]
fn secret_object_keys_are_masked() {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let output = json!([{"widget": "table", "from": "s | .json"}]);
    let result = json!({"success": true, "json": [{"hunter22": "x"}]});
    let mut run = Run::masking(&["hunter22"], steps, output, &[], &[ok(result)]);
    assert_shows(&mut run, &["•••"]);
    let table = run.shown();
    let result = run.press(&[KeyCode::Right]).shown();
    assert!(!(table + &result).contains("hunter22"));
}

/// The step list's note for a step with this call and result.
#[track_caller]
fn assert_summary(call: Value, result: Value, wanted: &str) {
    let mut run = Run::new(json!([call]), json!([]), &[], &[ok(result)]);
    assert_shows(&mut run, &[&format!("OK    step #1  {wanted} ")]);
}

#[test]
fn http_summary_has_the_status() {
    let call = json!({"http": {"url": "http://host"}});
    assert_summary(call, json!({"status": 200}), "HTTP 200 · 2ms");
}

#[test]
fn tcp_summary_says_connected() {
    let call = json!({"net": {"op": "tcp", "target": "host:1"}});
    assert_summary(call, json!({"connected": true}), "connected · 2ms");
}

#[test]
fn dns_summary_counts_addresses() {
    let call = json!({"net": {"op": "dns", "target": "host"}});
    let result = json!({"addresses": ["192.0.2.1"]});
    assert_summary(call, result, "1 address · 2ms");
}

#[test]
fn tls_summary_has_the_days_left() {
    let call = json!({"net": {"op": "tls", "target": "host:1"}});
    assert_summary(call, json!({"days_until_expiry": 185}), "185d left · 2ms");
}

#[test]
fn exec_summary_has_the_exit_code() {
    let call = json!({"exec": {"cmd": ["x"]}});
    assert_summary(call, json!({"exit_code": 0}), "exit 0 · 2ms");
}

#[test]
fn for_each_summary_counts_items() {
    let call = json!({"exec": {"cmd": ["x"]}, "for_each": "1, 2"});
    let result = json!([{"exit_code": 0}, {"exit_code": 0}]);
    assert_summary(call, result, "2 items · 2ms");
}

#[test]
fn transformed_result_is_not_summarised() {
    // Its fields can mean anything, whatever they are called.
    let call = json!({"http": {"url": "http://host"}, "transform": ".x"});
    let mut run = Run::new(json!([call]), json!([]), &[], &[ok(json!({"status": 200}))]);
    assert!(!run.shown().contains("HTTP 200"));
}

/// One `exec` step whose assert failed, followed by a skipped step.
fn failed_assert(output: Value) -> Run {
    let steps = json!([
        {"id": "lag", "exec": {"cmd": ["x"]}, "assert": ".ok"},
        {"id": "later", "exec": {"cmd": ["x"]}},
    ]);
    let result = json!({"success": true, "exit_code": 0});
    let outcomes = [
        (Verdict::Fail, Some("replica lag too high"), result),
        (Verdict::Skip, Some("previous step failed"), Value::Null),
    ];
    Run::new(steps, output, &[(0, "lag=90")], &outcomes)
}

#[test]
fn reason_for_a_failure_is_shown_above_what_the_step_printed() {
    let mut run = failed_assert(json!([]));
    assert_shows(&mut run, &["│replica lag too high", "│lag=90"]);
}

#[test]
fn hint_bar_has_the_reason_for_the_failure_not_for_skipped_steps() {
    let shown = failed_assert(json!([])).shown();
    let bar = shown.lines().last().unwrap();
    assert!(bar.contains("replica lag too high"), "{bar}");
}

/// What a panel shows for a result with the secret `hunter22` in its keys.
fn panel_with_secret_keys(widget: &str, jq: &str) -> String {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let output = json!([{"widget": widget, "from": format!("s | {jq}")}]);
    let result = json!({"success": true, "json": {"hunter22": "x"}});
    Run::masking(&["hunter22"], steps, output, &[], &[ok(result)]).shown()
}

#[test]
fn secret_key_turned_into_a_table_cell_is_masked() {
    let shown = panel_with_secret_keys("table", ".json | to_entries");
    assert!(
        shown.contains("•••") && !shown.contains("hunter22"),
        "{shown}"
    );
}

#[test]
fn secret_key_inside_a_table_cell_is_masked() {
    let shown = panel_with_secret_keys("table", "[{nested: .json}]");
    assert!(
        shown.contains("•••") && !shown.contains("hunter22"),
        "{shown}"
    );
}

#[test]
fn secret_key_turned_into_a_tree_value_is_masked() {
    let shown = panel_with_secret_keys("tree", ".json | keys");
    assert!(
        shown.contains("•••") && !shown.contains("hunter22"),
        "{shown}"
    );
}

#[test]
fn gauge_of_nan_is_explained() {
    // Prometheus returns numbers as text, and NaN for a division by zero.
    let shown = panel_message("gauge", "models | \"NaN\"");
    assert!(shown.contains("is not a number"), "{shown}");
}

/// A run in progress that has printed 50 lines.
fn running(output: Value) -> RunScreen {
    let step = json!({"id": "s", "exec": {"cmd": ["x"]}});
    let procedure = json!({"name": "check", "steps": [step], "output": output});
    let procedure = serde_json::from_value(procedure).unwrap();
    let mut screen = RunScreen::new(&procedure, json!({}), &Redactor::default());
    for n in 1..=50 {
        let line = format!("line {n:02}");
        screen.on_run_event(RunEvent::Output { step: 0, line });
    }
    screen
}

/// Press keys, then finish the run; returns what is shown afterwards.
fn finish_after(mut screen: RunScreen, keys: &[KeyCode]) -> String {
    for key in keys {
        let _ = screen.on_key(KeyEvent::from(*key));
        render(100, 16, |f| screen.render(f));
    }
    screen.on_done(Report {
        procedure: "check".into(),
        verdict: Verdict::Ok,
        steps: vec![StepReport {
            index: 0,
            id: Some("s".into()),
            verdict: Verdict::Ok,
            message: None,
            duration: Duration::from_millis(2),
            result: json!({"success": true, "json": [{"name": "disk"}]}),
        }],
        duration: Duration::from_millis(10),
        params: json!({}),
    });
    render(100, 16, |f| screen.render(f))
}

#[test]
fn finishing_does_not_move_output_that_is_scrolled_back() {
    let shown = finish_after(running(json!([])), &[KeyCode::Char('g')]);
    assert!(shown.contains("line 01"), "{shown}");
}

#[test]
fn declared_output_is_shown_after_looking_through_the_steps_during_the_run() {
    let output = json!([{"widget": "table", "from": "s | .json"}]);
    let keys = [KeyCode::Right, KeyCode::Right];
    let shown = finish_after(running(output), &keys);
    assert!(shown.contains("s | .json (1)"), "{shown}");
}

#[test]
fn long_text_is_wrapped() {
    let shown = panel_message("text", r#"models | "word " * 30 + "e" + "nd!""#);
    assert!(shown.contains("end!"), "{shown}");
}

#[test]
fn large_tree_is_shown_to_its_end() {
    let steps = json!([{"id": "pods", "http": {"url": "http://host"}}]);
    let output = json!([{"widget": "tree", "from": "pods | .json"}]);
    let pods: Vec<Value> = (0..600)
        .map(|n| json!({"name": format!("pod-{n}")}))
        .collect();
    let run = Run::new(steps, output, &[], &[ok(json!({"json": pods}))]);
    let mut run = run.press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["name: pod-599"]);
}

#[test]
fn table_has_the_columns_of_every_row() {
    let shown = panel_message(
        "table",
        r#"models | [{a: 1}, {a: 2, error: ("disk" + " full")}]"#,
    );
    assert!(shown.contains("disk full"), "{shown}");
}

#[test]
fn table_says_when_columns_are_left_out() {
    let jq = "models | [[range(10)] | map({key: \"c\\(.)\", value: .}) | from_entries]";
    let shown = panel_message("table", jq);
    assert!(shown.contains("8 of 10 columns"), "{shown}");
}

#[test]
fn skipped_run_says_why() {
    let why = "needs the command \"smartctl\", which was not found";
    let run = |output| {
        let steps = json!([{"id": "a", "exec": {"cmd": ["true"]}}]);
        let skipped = (Verdict::Skip, Some(why), Value::Null);
        Run::new(steps, output, &[], &[skipped])
    };
    let output = json!([{"widget": "log", "from": "a"}]);
    let panel = "step \"a\" was skipped: needs the command";
    assert_shows(&mut run(output), &["check — SKIP", panel]);
    // Without a panel, the skipped step is shown, where a long reason fits.
    let mut run = run(json!([]));
    assert_shows(&mut run, &["check — SKIP", "┌ SKIP ", "needs the command"]);
}
