//! How the run screen shows step results of different shapes.

use std::time::Duration;

use consolier_core::{Redactor, RunEvent, StepReport, Verdict};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;
use serde_json::{Value, json};

use super::run::RunScreen;
use super::run_tests::{Run, assert_shows, ok};
use super::snapshot_tests::render;

const RAW: KeyCode = KeyCode::Char('r');

/// A finished run of one step called `s` that printed nothing.
fn finished(call: Value, result: Value) -> Run {
    let mut step = call;
    step["id"] = json!("s");
    Run::new(json!([step]), json!([]), &[], &[ok(result)])
}

fn http(body: Value) -> Run {
    let result = json!({"success": true, "status": 200, "duration_ms": 14, "error": null,
        "json": body, "text": body.to_string()});
    finished(json!({"http": {"url": "http://host"}}), result)
}

/// One `exec` step that printed `line`, which was parsed as `parsed`.
fn exec(verdict: Verdict, line: &str, parsed: Value, stderr: &str) -> Run {
    let steps = json!([{"id": "s", "exec": {"cmd": ["x"]}}]);
    let result = json!({"success": verdict == Verdict::Ok, "exit_code": 0,
        "stdout": line, "stderr": stderr, "json": parsed});
    let mut lines = vec![(0, line)];
    if !stderr.is_empty() {
        lines.push((0, stderr));
    }
    Run::new(steps, json!([]), &lines, &[(verdict, None, result)])
}

#[test]
fn http_list_is_a_table_under_the_status() {
    let mut run = http(json!({"total": 2, "data": [
        {"id": "small", "status": {"value": "ready"}},
        {"id": "large", "status": {"value": "loading"}},
    ]}));
    insta::assert_snapshot!("result_http_100x16", run.shown());
}

#[test]
fn http_body_that_is_not_json_is_text() {
    let result = json!({"success": true, "status": 200, "duration_ms": 3,
        "json": null, "text": "all good\nbye"});
    let mut run = finished(json!({"http": {"url": "http://host"}}), result);
    assert_shows(&mut run, &["│HTTP 200 · 3ms", "│all good ", "│bye "]);
}

#[test]
fn http_without_a_body_says_so() {
    let result = json!({"success": true, "status": 204, "duration_ms": 3,
        "json": null, "text": ""});
    let mut run = finished(json!({"http": {"url": "http://host"}}), result);
    assert_shows(&mut run, &["│HTTP 204 · 3ms", "│the body is empty"]);
}

#[test]
fn sql_rows_are_a_table() {
    let result = json!({"success": true, "row_count": 1, "rows": [{"lag": 7, "node": "db1"}]});
    let mut run = finished(json!({"sql": {"conn": "db", "query": "q"}}), result);
    assert_shows(
        &mut run,
        &["s: result (1)", "│lag ", "node ", "│7 ", "db1 "],
    );
}

#[test]
fn sql_without_rows_says_so() {
    let result = json!({"success": true, "row_count": 0, "rows": []});
    let mut run = finished(json!({"sql": {"conn": "db", "query": "q"}}), result);
    assert_shows(&mut run, &["│no rows"]);
}

#[test]
fn kubernetes_list_shows_what_identifies_an_object() {
    let pod = json!({"kind": "Pod", "metadata": {"name": "web-1", "namespace": "shop",
        "creationTimestamp": "2026-12-01T10:00:00Z", "uid": "u-1"},
        "status": {"phase": "Running"}});
    let call = json!({"kubernetes": {"op": "list", "kind": "Pod"}});
    let result = json!({"success": true, "count": 1, "items": [pod]});
    let mut run = finished(call, result);
    insta::assert_snapshot!("result_kubernetes_100x16", run.shown());
}

#[test]
fn kubernetes_table_starts_with_the_name() {
    let pod = json!({"metadata": {"name": "web-1", "creationTimestamp": "2026-12-01T10:00:00Z"}});
    let call = json!({"kubernetes": {"op": "list", "kind": "Pod"}});
    let mut run = finished(call, json!({"success": true, "items": [pod]}));
    assert_shows(&mut run, &["││name ", "││web-1 "]);
}

#[test]
fn kubernetes_list_without_objects_says_so() {
    let call = json!({"kubernetes": {"op": "list", "kind": "Pod"}});
    let mut run = finished(call, json!({"success": true, "count": 0, "items": []}));
    assert_shows(&mut run, &["│no rows"]);
}

#[test]
fn nested_object_is_a_tree() {
    let mut run = http(json!({"db": {"pool": {"used": 3}}}));
    assert_shows(&mut run, &["│▾ db", "│  ▾ pool", "│    used: 3"]);
}

#[test]
fn transformed_result_is_shown_by_its_own_shape() {
    // It has a `status`, but no longer the one of the response.
    let call = json!({"http": {"url": "http://host"}, "transform": ".x"});
    let mut run = finished(call, json!({"status": 7, "json": "text"}));
    assert_shows(&mut run, &["│status ", "│json "]);
    assert!(!run.shown().contains("HTTP 7"));
}

#[test]
fn raw_json_can_be_shown_and_left_again() {
    let run = http(json!({"color": "red"}));
    let mut run = run.press(&[RAW]);
    assert_shows(&mut run, &["\"color\": \"red\"", "r formatted"]);
    let mut run = run.press(&[RAW]);
    assert_shows(&mut run, &["│color ", "r raw"]);
    assert!(!run.shown().contains("\"color\""));
}

#[test]
fn printed_json_is_shown_by_its_shape() {
    let mut run = exec(Verdict::Ok, r#"[{"a":1}]"#, json!([{"a": 1}]), "");
    assert_shows(&mut run, &["s: result (1)", "│a "]);
    let mut run = run.press(&[RAW]);
    assert_shows(&mut run, &["s: output (1 lines)", r#"[{"a":1}]"#]);
}

#[test]
fn printed_text_stays_as_it_is() {
    let mut run = exec(Verdict::Ok, "done", Value::Null, "");
    assert_shows(&mut run, &["│done"]);
    assert!(!run.shown().contains("r raw"));
}

#[test]
fn json_printed_next_to_an_error_message_stays_as_it_is() {
    let mut run = exec(Verdict::Ok, r#"{"a":1}"#, json!({"a": 1}), "deprecated!");
    assert_shows(&mut run, &[r#"{"a":1}"#, "deprecated!"]);
}

#[test]
fn failed_step_starts_with_its_raw_output() {
    let mut run = exec(Verdict::Fail, r#"{"a":1}"#, json!({"a": 1}), "");
    assert_shows(&mut run, &[r#"{"a":1}"#, "r formatted"]);
}

#[test]
fn table_shows_only_columns_that_fit_and_says_so() {
    let long = "x".repeat(25);
    let mut run = http(json!([{"a": long, "b": long, "c": long}]));
    assert_shows(&mut run, &["2 of 3 columns"]);
}

#[test]
fn columns_that_identify_a_row_come_first() {
    let row = json!({"company": {"motto": "m"}, "email": "e", "id": 1, "name": "n"});
    let shown = http(json!([row])).shown();
    assert!(shown.contains("││id "), "{shown}");
    let at = |column: &str| shown.find(column);
    assert!(at("││id ") < at("name "), "{shown}");
    assert!(at("name ") < at("email "), "{shown}");
    assert!(at("email ") < at("company.motto "), "{shown}");
}

#[test]
fn nested_values_come_after_the_simple_columns() {
    let mut run = http(json!([{"a": {"b": {"c": 1}}, "name": "n"}]));
    let shown = run.shown();
    let header = shown.lines().find(|l| l.contains("name")).unwrap();
    assert!(header.find("name") < header.rfind("a "), "{shown}");
}

#[test]
fn long_table_is_cut_and_says_so() {
    let rows: Vec<Value> = (0..5001).map(|n| json!({"n": n})).collect();
    let mut run = http(json!(rows));
    assert_shows(&mut run, &["first 5000 of 5001 rows"]);
}

#[test]
fn table_can_be_scrolled() {
    let rows: Vec<Value> = (0..50).map(|n| json!({"n": format!("row-{n}")})).collect();
    let mut run = http(json!(rows)).press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["│row-49 "]);
}

#[test]
fn text_under_a_status_can_be_scrolled_to_its_end() {
    let text: Vec<String> = (0..50).map(|n| format!("line-{n}")).collect();
    let result = json!({"success": true, "status": 200, "json": null, "text": text.join("\n")});
    let run = finished(json!({"http": {"url": "http://host"}}), result);
    let mut run = run.press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["HTTP 200", "line-49"]);
}

/// An HTTP body shown while `hunter2` is a secret.
fn with_secret(body: Value) -> String {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let result = json!({"success": true, "status": 200, "json": body, "text": ""});
    Run::masking(&["hunter2"], steps, json!([]), &[], &[ok(result)]).shown()
}

#[test]
fn secret_column_names_are_masked() {
    let shown = with_secret(json!([{"hunter2": 1, "in": {"hunter2": 2}}]));
    assert!(shown.contains("in.•••"), "{shown}");
    assert!(!shown.contains("hunter2"), "{shown}");
}

#[test]
fn secret_key_inside_a_cell_is_masked() {
    let shown = with_secret(json!([{"a": 1, "b": {"c": {"hunter2": 2}}}]));
    assert!(shown.contains("•••"), "{shown}");
    assert!(!shown.contains("hunter2"), "{shown}");
}

#[test]
fn secret_field_next_to_a_list_is_masked() {
    let shown = with_secret(json!({"hunter2": 1, "data": [{"a": 1}]}));
    assert!(shown.contains("•••: 1"), "{shown}");
    assert!(!shown.contains("hunter2"), "{shown}");
}

/// The color of the first cell of `text` on screen.
fn color_of(run: &mut Run, text: &str) -> Color {
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    terminal.draw(|f| run.screen.render(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let symbols: Vec<&str> = buffer.content.iter().map(|cell| cell.symbol()).collect();
    let wanted: Vec<String> = text.chars().map(String::from).collect();
    let at = symbols.windows(wanted.len()).position(|w| w == wanted);
    buffer.content[at.expect("not on screen")].fg
}

#[test]
fn raw_json_of_a_result_is_colored() {
    let mut run = http(json!({"color": "red"})).press(&[RAW]);
    assert_eq!(color_of(&mut run, "\"red\""), Color::Green);
}

#[test]
fn printed_json_is_colored() {
    let run = exec(Verdict::Ok, r#"{"a":"red"}"#, json!({"a": "red"}), "");
    assert_eq!(color_of(&mut run.press(&[RAW]), "\"red\""), Color::Green);
}

#[test]
fn printed_text_is_not_colored() {
    let mut run = exec(Verdict::Ok, r#"said "red""#, Value::Null, "");
    assert_eq!(color_of(&mut run, "\"red\""), Color::Reset);
}

#[test]
fn name_cut_off_at_the_edge_keeps_its_color() {
    // The pane is 58 wide and the name takes columns 55 to 60.
    let line = format!(r#"{{"a":"{}","last":1}}"#, "x".repeat(47));
    let run = exec(Verdict::Ok, &line, json!({"a": "x", "last": 1}), "");
    assert_eq!(color_of(&mut run.press(&[RAW]), "\"la│"), Color::Cyan);
}

/// Declared output of the `markdown` widget for a step that returned `value`.
fn markdown(value: Value) -> Run {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let output = json!([{"widget": "markdown", "from": "s | .json"}]);
    let result = json!({"json": value});
    Run::masking(&["hunter2"], steps, output, &[], &[ok(result)])
}

#[test]
fn markdown_output_is_drawn() {
    let mut run = markdown(json!("# Title\n- one\n- **two**"));
    assert_shows(&mut run, &["│Title ", "│  • one ", "│  • two "]);
}

#[test]
fn markdown_output_can_be_scrolled_to_its_end() {
    let items: Vec<String> = (0..50).map(|n| format!("- item-{n}")).collect();
    let mut run = markdown(json!(items.join("\n"))).press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["• item-49"]);
}

#[test]
fn markdown_output_masks_secrets() {
    let mut run = markdown(json!("- **hunter2** and `hunter2`"));
    assert_shows(&mut run, &["• ••• and •••"]);
}

#[test]
fn data_in_a_markdown_panel_keeps_its_lines() {
    let mut run = markdown(json!({"a": 1, "b": 2}));
    assert_shows(&mut run, &["│{", "\"a\": 1,", "\"b\": 2"]);
}

#[test]
fn secret_key_in_a_markdown_panel_is_masked() {
    let mut run = markdown(json!({"hunter2": 1}));
    assert_shows(&mut run, &["\"•••\": 1"]);
}

#[test]
fn long_data_in_a_markdown_panel_is_wrapped() {
    let mut run = markdown(json!({"message": format!("{} END", "word ".repeat(30))}));
    assert_shows(&mut run, &["END\""]);
}

/// An `exec` step that is still running.
fn running() -> RunScreen {
    let step = json!({"id": "s", "exec": {"cmd": ["x"]}});
    let procedure = json!({"name": "check", "steps": [step]});
    let procedure = serde_json::from_value(procedure).unwrap();
    RunScreen::new(&procedure, json!({}), &Redactor::default())
}

fn printed(line: &str) -> RunEvent {
    RunEvent::Output {
        step: 0,
        line: line.into(),
    }
}

fn step_finished(stdout: &str, parsed: Value) -> RunEvent {
    RunEvent::StepFinished(StepReport {
        index: 0,
        id: Some("s".into()),
        verdict: Verdict::Ok,
        message: None,
        duration: Duration::from_millis(2),
        result: json!({"success": true, "exit_code": 0, "stdout": stdout, "stderr": "",
            "json": parsed}),
    })
}

/// The screen after these events, with the step selected from the start.
fn after(events: Vec<RunEvent>) -> String {
    let mut screen = running();
    let _ = screen.on_key(KeyCode::Right.into());
    for event in events {
        screen.on_run_event(event);
        render(100, 16, |f| screen.render(f));
    }
    render(100, 16, |f| screen.render(f))
}

#[test]
fn text_that_arrives_after_the_step_finished_is_shown_as_text() {
    let shown = after(vec![
        step_finished("one\ntwo\n", Value::Null),
        printed("one"),
        printed("two"),
    ]);
    assert!(shown.contains("s: output (2 lines)"), "{shown}");
    assert!(shown.contains("│one "), "{shown}");
}

#[test]
fn json_that_arrives_after_the_step_finished_is_formatted() {
    let shown = after(vec![
        printed("{"),
        step_finished("{\n\"a\": 1}\n", json!({"a": 1})),
        printed("\"a\": 1}"),
    ]);
    assert!(shown.contains("│a  "), "{shown}");
}

#[test]
fn output_of_an_earlier_attempt_is_not_hidden_by_json() {
    let shown = after(vec![
        printed("connection refused"),
        printed("{\"a\":1}"),
        step_finished("{\"a\":1}\n", json!({"a": 1})),
    ]);
    assert!(shown.contains("connection refused"), "{shown}");
}

#[test]
fn finishing_does_not_change_a_step_that_is_being_read() {
    let lines: Vec<String> = (0..50).map(|n| format!("{n},")).collect();
    let stdout = format!("[\n{}\n0]\n", lines.join("\n"));
    let mut screen = running();
    let _ = screen.on_key(KeyCode::Right.into());
    for line in stdout.lines() {
        screen.on_run_event(printed(line));
    }
    render(100, 16, |f| screen.render(f));
    let _ = screen.on_key(KeyCode::Up.into());
    let before = render(100, 16, |f| screen.render(f));
    screen.on_run_event(step_finished(&stdout, json!([1])));
    let after = render(100, 16, |f| screen.render(f));
    // The last line shown before is still the last one.
    let last = |shown: &str| {
        shown
            .lines()
            .nth(13)
            .map(|l| l.chars().skip(40).collect::<String>())
    };
    assert_eq!(last(&before), last(&after), "{after}");
}

#[test]
fn values_next_to_a_list_say_when_they_are_cut() {
    let mut run = http(json!({"note": "word ".repeat(80), "z": 1, "data": [{"a": 1}]}));
    assert_shows(&mut run, &["…"]);
}

#[test]
fn kubernetes_table_says_that_it_is_a_selection() {
    let event = json!({"metadata": {"name": "web-1.1"}, "reason": "BackOff"});
    let call = json!({"kubernetes": {"op": "list", "kind": "Event"}});
    let mut run = finished(call, json!({"success": true, "items": [event]}));
    assert_shows(&mut run, &["main fields only"]);
}

#[test]
fn nested_field_does_not_replace_one_with_the_same_name() {
    let mut run = http(json!([{"a.b": "first", "a": {"b": "second"}}]));
    assert_shows(&mut run, &["first", "second"]);
}
