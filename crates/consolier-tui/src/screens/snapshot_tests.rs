//! Screen-level regression tests: every screen renders into a TestBackend at
//! fixed sizes; insta diffs the character buffer against committed snapshots
//! (`snapshots/*.snap`). Content and layout are covered; colors are not.
//! To accept an intentional change: `INSTA_UPDATE=always cargo test -p
//! consolier-tui`, review the .snap diff, commit it.

use std::time::Duration;

use consolier_core::{
    Redactor, Report, RunEvent, SectionEvent, SectionReport, StepReport, Verdict,
};
use consolier_spec::{Deck, DeckFile, LoadedSection, Procedure, Section, View};
use indexmap::IndexMap;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

use super::form::FormScreen;
use super::home::HomeScreen;
use super::run::RunScreen;
use super::section_run::SectionRunScreen;
use super::view::ViewScreen;
use crate::app::{Nav, Screen};

pub(super) fn render(width: u16, height: u16, draw: impl FnOnce(&mut ratatui::Frame)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal.draw(draw).expect("draw");
    let buffer = terminal.backend().buffer();
    let area = buffer.area;
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        let mut line = String::new();
        for x in area.left()..area.right() {
            line.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

const SECTION_YAML: &str = r#"
section: Services
doc: systemd units for the snapshot deck.
views:
  - name: Units
    doc: All units; r restarts the selected one.
    refresh: 5s
    sources:
      units: {exec: {cmd: ["systemctl", "list-units", "--output=json"]}}
      journal: {exec: {cmd: ["journalctl", "-n", "50"]}}
    layout:
      direction: horizontal
      children:
        - size: "60%"
          widget:
            type: table
            from: 'units | .json'
            columns: [unit, active, description]
            filter: true
            highlight: {when: '.active != "active"', style: warn}
        - size: "40%"
          direction: vertical
          children:
            - widget: {type: keyvalue, from: 'units | .json[$selected]'}
            - widget: {type: log, from: journal}
    actions:
      - {key: r, run: restart-unit, params: {unit: "{{ row.unit }}"}}
procedures:
  - name: restart-unit
    doc: Restart a systemd unit and verify it comes back active.
    destructive: true
    params:
      - {name: unit, type: string, required: true, pattern: '^[\w.@-]+$'}
      - {name: wait, type: duration, default: 2s, doc: delay between state polls}
      - {name: mode, type: choice, default: normal, choices: [normal, force]}
    steps:
      - {id: restart, exec: {cmd: ["systemctl", "restart", "{{ params.unit }}"]}}
      - {id: state, exec: {cmd: ["systemctl", "is-active", "{{ params.unit }}"]}}
  - name: journal-errors
    doc: Journal errors since the last boot.
    steps:
      - {id: errors, exec: {cmd: ["journalctl", "-p", "err"]}}
"#;

fn deck() -> Deck {
    let meta: DeckFile =
        serde_yaml_ng::from_str("name: snapshot-deck\ndoc: a deck for tests\n").unwrap();
    let section: Section = serde_yaml_ng::from_str(SECTION_YAML).unwrap();
    Deck {
        root: "/dev/null".into(),
        meta,
        sections: vec![LoadedSection {
            file: "services.yaml".into(),
            section,
        }],
    }
}

fn find_view(deck: &Deck, name: &str) -> View {
    deck.sections[0]
        .section
        .views
        .iter()
        .find(|v| v.name == name)
        .unwrap()
        .clone()
}

fn find_procedure(deck: &Deck, name: &str) -> Procedure {
    deck.sections[0]
        .section
        .procedures
        .iter()
        .find(|p| p.name == name)
        .unwrap()
        .clone()
}

fn units_snapshot() -> IndexMap<String, serde_json::Value> {
    let mut data = IndexMap::new();
    data.insert(
        "units".to_string(),
        json!({"success": true, "json": [
            {"unit": "sshd.service", "active": "active", "description": "OpenSSH server"},
            {"unit": "nginx.service", "active": "failed", "description": "Web server"},
            {"unit": "cron.service", "active": "active", "description": "Scheduler"},
        ]}),
    );
    data.insert(
        "journal".to_string(),
        json!({"success": true, "stdout": "Sep 01 12:00:00 host sshd[1]: started\nSep 01 12:00:01 host nginx[2]: exited\n"}),
    );
    data
}

#[test]
fn home_screen() {
    let deck = deck();
    let mut screen = HomeScreen::new(&deck);
    insta::assert_snapshot!("home_80x24", render(80, 24, |f| screen.render(f)));
}

#[test]
fn view_screen_with_data() {
    let deck = deck();
    let mut screen = ViewScreen::new(find_view(&deck, "Units"), &Redactor::default());
    screen.set_snapshot(units_snapshot());
    insta::assert_snapshot!("view_units_80x24", render(80, 24, |f| screen.render(f)));
    insta::assert_snapshot!("view_units_120x40", render(120, 40, |f| screen.render(f)));
}

#[test]
fn view_screen_filtered() {
    let deck = deck();
    let mut screen = ViewScreen::new(find_view(&deck, "Units"), &Redactor::default());
    screen.set_snapshot(units_snapshot());
    // A first render teaches the screen its table is filterable (as in the
    // real event loop, where drawing always precedes input).
    let _ = render(80, 24, |f| screen.render(f));
    // Type "/ngi<enter>" so only nginx remains; title shows the filter and 1/3.
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    for code in [
        KeyCode::Char('/'),
        KeyCode::Char('n'),
        KeyCode::Char('g'),
        KeyCode::Char('i'),
        KeyCode::Enter,
    ] {
        let _ = screen.on_key(KeyEvent::from(code));
    }
    insta::assert_snapshot!(
        "view_units_filtered_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

#[test]
fn view_degrades_gracefully_without_data() {
    let deck = deck();
    let mut screen = ViewScreen::new(find_view(&deck, "Units"), &Redactor::default());
    let mut data = IndexMap::new();
    // The units call failed outright (say, no systemd on this host)…
    data.insert(
        "units".to_string(),
        json!({"success": false, "error": "exec \"systemctl\": No such file or directory (os error 2)"}),
    );
    // …and the journal call succeeded but its stdout was not JSON.
    data.insert(
        "journal".to_string(),
        json!({"success": true, "stdout": "plain text, no JSON here", "json": null}),
    );
    screen.set_snapshot(data);
    // The table and keyvalue panes must show the source's error; the log pane
    // shows its plain stdout; nothing shows a raw jq error.
    insta::assert_snapshot!(
        "view_units_no_data_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

fn stage_snapshot() -> IndexMap<String, serde_json::Value> {
    let mut data = IndexMap::new();
    data.insert(
        "units".to_string(),
        json!({"success": true, "json": [
            {"unit": "a.service", "stage": "production"},
        ]}),
    );
    data
}

#[test]
fn view_displays_redacted_values_but_actions_prefill_raw_rows() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    let view: View = serde_json::from_value(json!({
        "name": "StageView",
        "sources": {"units": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "table", "from": "units | .json", "columns": ["unit", "stage"]}},
        "actions": [
            {"key": "r", "run": "restart-unit", "params": {"stage": "{{ row.stage }}"}}
        ]
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["production".to_string()]));
    screen.set_snapshot(stage_snapshot());
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        !shown.contains("production"),
        "secret value displayed in the table:\n{shown}"
    );
    assert!(shown.contains("•••"), "expected a masked cell:\n{shown}");
    // The row action prefills from the RAW row: pressing Enter in the
    // form must submit the real value, not the masked display text.
    match screen.on_key(KeyEvent::from(KeyCode::Char('r'))) {
        Nav::OpenForm { prefill, .. } => assert_eq!(prefill["stage"].as_str(), "production"),
        _ => panic!("expected the r action to open the form"),
    }
}

#[test]
fn view_status_assert_evaluates_against_raw_values() {
    let view: View = serde_json::from_value(json!({
        "name": "StageStatus",
        "sources": {"units": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "status",
            "assert": ".units.json[0].stage == \"production\"",
            "label": "stage correct"}}
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["production".to_string()]));
    screen.set_snapshot(stage_snapshot());
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        shown.contains("OK"),
        "status assert must run on raw values:\n{shown}"
    );
    assert!(!shown.contains("production"), "secret displayed:\n{shown}");
}

#[test]
fn view_error_panel_redacts_source_errors() {
    let view: View = serde_json::from_value(json!({
        "name": "ErrView",
        "sources": {"units": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "text", "from": "units"}}
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["production".to_string()]));
    let mut data = IndexMap::new();
    data.insert(
        "units".to_string(),
        json!({"success": false, "error": "bad production happened"}),
    );
    screen.set_snapshot(data);
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        !shown.contains("production"),
        "secret displayed in the error panel:\n{shown}"
    );
    assert!(shown.contains("•••"), "expected a masked error:\n{shown}");
}

#[test]
fn table_header_masks_secret_column_names_but_values_stay_under_their_headings() {
    // A column *named* by a secret value: the header is masked at draw
    // time, but the value under it must still be P-VAL (key masking in
    // the snapshot copy used to leave the cell empty / shift values).
    let view: View = serde_json::from_value(json!({
        "name": "StageTable",
        "sources": {"units": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "table", "from": "units | .json",
            "columns": ["aaa", "production", "zzz"]}}
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["production".to_string()]));
    let mut data = IndexMap::new();
    data.insert(
        "units".to_string(),
        json!({"success": true, "json": [
            {"aaa": "A-VAL", "production": "P-VAL", "zzz": "Z-VAL"},
        ]}),
    );
    screen.set_snapshot(data);
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        !shown.contains("production"),
        "secret column name displayed in the header:\n{shown}"
    );
    assert!(shown.contains("•••"), "expected a masked header:\n{shown}");
    for value in ["A-VAL", "P-VAL", "Z-VAL"] {
        assert!(shown.contains(value), "value {value} missing:\n{shown}");
    }
    // Values stay under their own headings: A-VAL appears before P-VAL
    // before Z-VAL on the data line (column order is preserved).
    let line = shown
        .lines()
        .find(|l| l.contains("A-VAL"))
        .expect("data line");
    let (a, p, z) = (
        line.find("A-VAL").unwrap(),
        line.find("P-VAL").unwrap(),
        line.find("Z-VAL").unwrap(),
    );
    assert!(
        a < p && p < z,
        "values shifted under wrong headings:\n{line}"
    );
}

#[test]
fn table_sort_marker_masks_a_secret_column_name() {
    let view: View = serde_json::from_value(json!({
        "name": "StageTable",
        "sources": {"units": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "table", "from": "units | .json",
            "columns": ["aaa", "production"], "sort": "production"}}
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["production".to_string()]));
    let mut data = IndexMap::new();
    data.insert(
        "units".to_string(),
        json!({"success": true, "json": [{"aaa": "A-VAL", "production": "P-VAL"}]}),
    );
    screen.set_snapshot(data);
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        shown.contains("↕•••↑"),
        "expected a masked marker:\n{shown}"
    );
    assert!(
        !shown.contains("production"),
        "secret column name displayed in the title:\n{shown}"
    );
}

#[test]
fn form_screen() {
    let deck = deck();
    let mut prefill = IndexMap::new();
    prefill.insert("unit".to_string(), "nginx.service".to_string());
    let mut screen = FormScreen::new(
        find_procedure(&deck, "restart-unit"),
        &prefill,
        &Redactor::default(),
        false,
    );
    insta::assert_snapshot!(
        "form_restart_unit_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

#[test]
fn run_screen_streaming_and_finished() {
    let deck = deck();
    let procedure = find_procedure(&deck, "restart-unit");
    let params = json!({"unit": "nginx.service", "wait": "2s", "mode": "normal"});
    let mut screen = RunScreen::new(&procedure, params.clone(), &Redactor::default());

    screen.on_run_event(RunEvent::StepStarted {
        index: 0,
        id: Some("restart".into()),
    });
    for i in 1..=3 {
        screen.on_run_event(RunEvent::Output {
            step: 0,
            line: format!("restarting… step output {i}"),
        });
    }
    let restart = StepReport {
        index: 0,
        id: Some("restart".into()),
        verdict: Verdict::Ok,
        message: None,
        duration: Duration::from_millis(150),
        result: json!({"success": true, "exit_code": 0}),
    };
    screen.on_run_event(RunEvent::StepFinished(restart.clone()));
    screen.on_run_event(RunEvent::StepStarted {
        index: 1,
        id: Some("state".into()),
    });
    insta::assert_snapshot!(
        "run_in_progress_80x24",
        render(80, 24, |f| screen.render(f))
    );

    let state = StepReport {
        index: 1,
        id: Some("state".into()),
        verdict: Verdict::Warn,
        message: Some("state flapped once".into()),
        duration: Duration::from_millis(90),
        result: json!({"success": true, "exit_code": 0}),
    };
    screen.on_run_event(RunEvent::StepFinished(state.clone()));
    screen.on_done(Report {
        procedure: "restart-unit".into(),
        verdict: Verdict::Warn,
        steps: vec![restart, state],
        duration: Duration::from_millis(2340),
        params,
    });
    insta::assert_snapshot!("run_finished_80x24", render(80, 24, |f| screen.render(f)));
}

#[test]
fn run_screen_scrolled_to_top_keeps_full_window() {
    let deck = deck();
    let procedure = find_procedure(&deck, "journal-errors");
    let mut screen = RunScreen::new(&procedure, json!({}), &Redactor::default());
    for i in 1..=100 {
        screen.on_run_event(RunEvent::Output {
            step: 0,
            line: format!("log line {i:03}"),
        });
    }
    // Scroll far past the top: the pane must still show a FULL window
    // starting at line 001 (the regression this suite exists for).
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    for _ in 0..500 {
        let _ = screen.on_key(KeyEvent::from(KeyCode::Up));
    }
    insta::assert_snapshot!(
        "run_scrolled_top_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

#[test]
fn section_run_screen() {
    let mut screen = SectionRunScreen::new(
        "Services".into(),
        vec!["restart-unit".into(), "journal-errors".into()],
    );
    screen.on_event(SectionEvent::ProcedureStarted {
        index: 0,
        name: "restart-unit".into(),
    });
    screen.on_event(SectionEvent::ProcedureFinished {
        index: 0,
        verdict: Verdict::Skip,
        reason: Some("destructive; run it explicitly".into()),
    });
    screen.on_event(SectionEvent::ProcedureStarted {
        index: 1,
        name: "journal-errors".into(),
    });
    screen.on_event(SectionEvent::Run(RunEvent::Output {
        step: 0,
        line: "checking journal…".into(),
    }));
    screen.on_event(SectionEvent::ProcedureFinished {
        index: 1,
        verdict: Verdict::Ok,
        reason: None,
    });
    screen.on_done(SectionReport {
        section: "Services".into(),
        verdict: Verdict::Ok,
        reports: vec![],
        duration: Duration::from_millis(1500),
    });
    let shown = render(80, 24, |f| screen.render(f));
    // Wrapped, not cut.
    let reason = "restart-unit: SKIP — destructive; run it";
    assert!(
        shown.contains(reason) && shown.contains("│explicitly "),
        "{shown}"
    );
    insta::assert_snapshot!(
        "section_run_finished_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

/// The output of a section run after one procedure failed.
fn failed_section(reason: &str) -> SectionRunScreen {
    let mut screen = SectionRunScreen::new("S".into(), vec!["p".into()]);
    screen.on_event(SectionEvent::ProcedureFinished {
        index: 0,
        verdict: Verdict::Fail,
        reason: Some(reason.into()),
    });
    screen
}

#[test]
fn reason_keeps_its_lines_and_their_indentation() {
    let mut screen = failed_section("first\n    ^ second");
    let shown = render(80, 24, |f| screen.render(f));
    assert!(shown.contains("output (2 lines)"), "{shown}");
    assert!(
        shown.contains("│p: FAIL — first ") && shown.contains("│    ^ second "),
        "{shown}"
    );
}

#[test]
fn reason_is_whole_at_every_width() {
    let words: Vec<String> = (10..40).map(|n| format!("word{n}")).collect();
    for between in [" ", "\t"] {
        let mut screen = failed_section(&words.join(between));
        for width in [160, 80, 120, 60] {
            let shown = render(width, 40, |f| screen.render(f));
            for word in &words {
                assert!(shown.contains(word), "{word} at {width}:\n{shown}");
            }
        }
    }
}

#[test]
fn spec_easter_egg_via_konami() {
    use crate::app::{App, Screen};
    use ratatui::crossterm::event::KeyEvent;
    // A deck that exists on disk so the egg can read its own YAML back.
    let dir = std::env::temp_dir().join(format!("consolier-egg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("deck.yaml"), "name: egg-deck\n").unwrap();
    std::fs::write(dir.join("s.yaml"), SECTION_YAML).unwrap();
    let deck = consolier_spec::load_deck(&dir).unwrap();

    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        Default::default(),
        events_tx,
    );
    for code in super::spec::KONAMI {
        app.on_key(KeyEvent::from(code));
    }
    assert!(
        matches!(app.screens.last(), Some(Screen::Spec(_))),
        "egg did not open"
    );
    insta::assert_snapshot!(
        "spec_egg_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn form_live_choices_lifecycle() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    // A procedure whose param fetches its options live.
    let section: Section = serde_yaml_ng::from_str(
        r#"
section: S
procedures:
  - name: pick
    params:
      - name: unit
        type: choice
        required: true
        choices_from:
          exec: {cmd: ["true"]}
          transform: ".json[].unit"
    steps:
      - {id: s, exec: {cmd: ["true"]}}
"#,
    )
    .unwrap();
    let procedure = section.procedures[0].clone();
    let mut screen = FormScreen::new(procedure, &IndexMap::new(), &Redactor::default(), false);
    insta::assert_snapshot!(
        "form_choices_loading_80x24",
        render(80, 24, |f| screen.render(f))
    );

    // While loading, enter refuses (required, empty), typing still works.
    assert!(matches!(
        screen.on_key(KeyEvent::from(KeyCode::Enter)),
        Nav::None
    ));

    screen.set_choices(
        "unit",
        Ok(vec!["sshd.service".into(), "cron.service".into()]),
    );
    // Empty field adopted the first option; cycling moves through the list.
    insta::assert_snapshot!(
        "form_choices_ready_80x24",
        render(80, 24, |f| screen.render(f))
    );
    let _ = screen.on_key(KeyEvent::from(KeyCode::Right));
    match screen.on_key(KeyEvent::from(KeyCode::Enter)) {
        Nav::Run { params, .. } => assert_eq!(params["unit"], "cron.service"),
        _ => panic!("expected the form to submit"),
    }

    // A failed fetch degrades to free text.
    let mut screen = FormScreen::new(
        section.procedures[0].clone(),
        &IndexMap::new(),
        &Redactor::default(),
        false,
    );
    screen.set_choices("unit", Err("boom".into()));
    insta::assert_snapshot!(
        "form_choices_failed_80x24",
        render(80, 24, |f| screen.render(f))
    );
}

#[test]
fn form_displays_redacted_choice_but_submits_the_raw_value() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    let procedure: Procedure = serde_json::from_value(json!({
        "name": "stage-pick",
        "doc": "pick a stage",
        "params": [
            {"name": "stage", "type": "choice", "required": true, "doc": "the stage"}
        ],
        "steps": [{"exec": {"cmd": ["true"]}}]
    }))
    .unwrap();
    let mut screen = FormScreen::new(
        procedure,
        &IndexMap::new(),
        &Redactor::new(vec!["production".to_string()]),
        false,
    );
    // An empty field adopts the first option — the secret one.
    screen.set_choices("stage", Ok(vec!["production".into(), "staging".into()]));
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        !shown.contains("production"),
        "secret choice displayed raw:\n{shown}"
    );
    assert!(shown.contains("•••"), "expected a masked choice:\n{shown}");
    match screen.on_key(KeyEvent::from(KeyCode::Enter)) {
        Nav::Run { params, .. } => assert_eq!(params["stage"], "production"),
        _ => panic!("expected the form to submit the raw value"),
    }
}

#[test]
fn run_screen_params_bar_redacts_secrets_before_any_step_message() {
    let procedure: Procedure = serde_json::from_value(json!({
        "name": "guarded",
        "doc": "needs a token",
        "params": [
            {"name": "token", "type": "secret", "required": true, "doc": "the token"}
        ],
        "steps": [{"id": "x", "exec": {"cmd": ["true"]}}]
    }))
    .unwrap();
    let mut screen = RunScreen::new(
        &procedure,
        json!({"token": "PARAMSECRET99"}),
        &Redactor::new(vec!["PARAMSECRET99".to_string()]),
    );
    let shown = render(80, 24, |f| screen.render(f));
    assert!(
        !shown.contains("PARAMSECRET99"),
        "secret param shown in the params bar:\n{shown}"
    );
    assert!(shown.contains("•••"), "expected a masked param:\n{shown}");
}

#[tokio::test]
async fn paramless_procedure_skips_the_form() {
    use crate::app::{App, Screen};
    let deck = deck();
    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        Default::default(),
        events_tx,
    );

    // No params -> straight to the run screen, no empty form in between.
    app.open_form("journal-errors", &Default::default(), false);
    assert!(
        matches!(app.screens.last(), Some(Screen::Run(..))),
        "expected Run screen"
    );

    // Params -> the form, as before.
    app.screens.truncate(1);
    app.open_form("restart-unit", &Default::default(), false);
    assert!(
        matches!(app.screens.last(), Some(Screen::Form(_))),
        "expected Form screen"
    );

    // Destructive without params -> the confirm dialog, not a silent run.
    app.screens.truncate(1);
    app.confirm = None;
    // restart-unit is destructive but has params; journal-errors is not
    // destructive. Cover the destructive+paramless combination directly:
    app.request_run("restart-unit".into(), json!({"unit": "x"}), false);
    assert!(
        app.confirm.is_some(),
        "destructive must arm the confirm dialog"
    );
}

#[test]
fn log_drawer_overlay() {
    use crate::app::{App, Screen};
    use consolier_core::obs::{LogBuffer, LogLine};
    let deck = deck();
    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let logs = std::sync::Arc::new(LogBuffer::default());
    for (level, target, message) in [
        (
            tracing::Level::INFO,
            "run",
            "started procedure=restart-unit",
        ),
        (
            tracing::Level::WARN,
            "view",
            "exec \"systemctl\" exited with 1",
        ),
        (
            tracing::Level::ERROR,
            "plugin",
            "handshake with echo: closed stdout",
        ),
    ] {
        logs.push(LogLine {
            epoch_secs: 45_296, // 12:34:56 UTC — deterministic
            level,
            target: target.into(),
            message: message.into(),
        });
    }
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        logs,
        events_tx,
    );
    app.logs_open = true;
    app.logs_focused = true;
    insta::assert_snapshot!(
        "log_drawer_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );

    // `l` cycles the minimum level; at ≥WARN only warn+error remain.
    app.logs_min_level = tracing::Level::WARN;
    insta::assert_snapshot!(
        "log_drawer_warn_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );

    // esc releases focus: the drawer stays open as a tail while the home
    // screen underneath takes keys again (j moves its selection, not the
    // drawer scroll).
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    app.logs_min_level = tracing::Level::DEBUG;
    app.on_key(KeyEvent::from(KeyCode::Esc));
    assert!(
        app.logs_open && !app.logs_focused,
        "esc must blur, not close"
    );
    assert!(
        matches!(app.screens.last(), Some(Screen::Home(_))),
        "home underneath"
    );
    app.on_key(KeyEvent::from(KeyCode::Char('j')));
    insta::assert_snapshot!(
        "log_drawer_blurred_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );

    // F12 refocuses; F12 again closes.
    app.on_key(KeyEvent::from(KeyCode::F(12)));
    assert!(app.logs_focused, "F12 must refocus a blurred drawer");
    app.on_key(KeyEvent::from(KeyCode::F(12)));
    assert!(!app.logs_open, "F12 on a focused drawer must close it");
}

#[test]
fn drawer_focus_state_machine_via_keys() {
    use crate::app::App;
    use consolier_core::obs::{LogBuffer, LogLine};
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let deck = deck();
    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let logs = std::sync::Arc::new(LogBuffer::default());
    for i in 0..30 {
        logs.push(LogLine {
            epoch_secs: 60 + i,
            level: tracing::Level::INFO,
            target: "run".into(),
            message: format!("event {i}"),
        });
    }
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        logs,
        events_tx,
    );
    let key = |app: &mut App, code: KeyCode| app.on_key(KeyEvent::from(code));

    // Hidden -> F12 opens AND focuses.
    key(&mut app, KeyCode::F(12));
    assert!(app.logs_open && app.logs_focused, "F12 must open focused");

    // While focused, scroll/level keys belong to the drawer, not the screen.
    key(&mut app, KeyCode::Char('k'));
    assert!(
        app.logs_scroll.is_some(),
        "k must scroll the focused drawer"
    );
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(
        app.logs_min_level,
        tracing::Level::INFO,
        "l must cycle the level"
    );
    key(&mut app, KeyCode::Char('G'));
    assert!(app.logs_scroll.is_none(), "G must resume following");

    // esc blurs (stays open); the same keys now fall through to the screen.
    key(&mut app, KeyCode::Esc);
    assert!(
        app.logs_open && !app.logs_focused,
        "esc must blur, not close"
    );
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(
        app.logs_min_level,
        tracing::Level::INFO,
        "blurred drawer must not eat keys"
    );

    // q while focused closes; from hidden the cycle restarts cleanly.
    key(&mut app, KeyCode::F(12));
    assert!(app.logs_focused, "F12 must refocus a blurred drawer");
    key(&mut app, KeyCode::Char('q'));
    assert!(
        !app.logs_open && !app.logs_focused,
        "q must close the focused drawer"
    );
}

#[test]
fn help_screen() {
    let mut screen = super::help::HelpScreen::new();
    insta::assert_snapshot!("help_80x24", render(80, 24, |f| screen.render(f)));
}

#[test]
fn question_mark_opens_help_except_while_typing() {
    use crate::app::{App, Screen};
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let deck = deck();
    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        Default::default(),
        events_tx,
    );

    // On home, `?` shows the keys, then the manual, and then closes it.
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    assert!(app.keys_window.is_some() && app.screens.len() == 1);
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    assert!(
        matches!(app.screens.last(), Some(Screen::Help(_))),
        "? must open help"
    );
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    assert!(
        matches!(app.screens.last(), Some(Screen::Home(_))),
        "? must close help"
    );

    // In a form, `?` is a typed character, not the help key.
    app.open_form("restart-unit", &Default::default(), false);
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    assert!(
        matches!(app.screens.last(), Some(Screen::Form(_))) && app.keys_window.is_none(),
        "? while typing must stay in the form"
    );
}

#[test]
fn palette_and_confirm_overlays() {
    use crate::app::{App, Confirm, Palette};
    let deck = deck();
    let (events_tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        deck,
        json!({}),
        consolier_core::Registry::default(),
        consolier_core::Redactor::default(),
        Default::default(),
        events_tx,
    );

    app.palette = Some(Palette {
        input: "res".into(),
        selected: 0,
    });
    insta::assert_snapshot!(
        "palette_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );

    app.palette = None;
    app.confirm = Some(Confirm {
        message: "Run destructive procedure restart-unit?".into(),
        procedure: "restart-unit".into(),
        params: json!({}),
    });
    insta::assert_snapshot!(
        "confirm_80x24",
        render(80, 24, |f| super::render(&mut app, f))
    );
}

/// Names in `Größe/…` that the palette finds for this input.
fn palette_matches(input: &str) -> Vec<String> {
    use crate::app::{Palette, PaletteItem};

    let mut deck = deck();
    deck.sections[0].section = serde_yaml_ng::from_str(
        "section: Größe\nprocedures:\n  - {name: prüfen, steps: []}\n  - {name: löschen, steps: []}\n",
    )
    .unwrap();
    let palette = Palette {
        input: input.into(),
        selected: 0,
    };
    palette
        .matches(&deck)
        .into_iter()
        .map(|item| match item {
            PaletteItem::View { name, .. } | PaletteItem::Procedure { name, .. } => name,
        })
        .collect()
}

#[test]
fn palette_finds_names_by_their_non_ascii_letters() {
    assert_eq!(palette_matches("ößü"), ["prüfen"]);
}

#[test]
fn palette_needs_a_repeated_letter_to_occur_twice() {
    // "größe/löschen" has two ö, "größe/prüfen" only one.
    assert_eq!(palette_matches("öö"), ["löschen"]);
}

/// A view with one `markdown` widget, as `widget` describes it.
fn markdown_view(widget: serde_json::Value) -> String {
    let view: View = serde_json::from_value(json!({
        "name": "Notes",
        "sources": {"notes": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": widget}
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::new(vec!["hunter2".to_string()]));
    let mut data = indexmap::IndexMap::new();
    data.insert(
        "notes".to_string(),
        json!({"success": true, "stdout": "## Today\n- **one** hunter2\n"}),
    );
    screen.set_snapshot(data);
    render(80, 24, |f| screen.render(f))
}

#[test]
fn view_draws_markdown_written_in_the_deck() {
    let shown = markdown_view(json!({"type": "markdown", "content": "# Hi\n1. `a`\n2. b"}));
    assert!(shown.contains("│Hi "), "{shown}");
    assert!(shown.contains("│  1. a "), "{shown}");
}

#[test]
fn view_draws_markdown_from_a_source_with_secrets_masked() {
    let shown = markdown_view(json!({"type": "markdown", "from": "notes"}));
    assert!(shown.contains("│Today "), "{shown}");
    assert!(shown.contains("│  • one ••• "), "{shown}");
}

#[test]
fn view_shows_text_as_it_is() {
    let shown = markdown_view(json!({"type": "text", "from": "notes"}));
    assert!(shown.contains("│## Today "), "{shown}");
}

/// A table of pods in a pane of this width, as drawn.
fn pods_table(width: u16) -> String {
    let view: View = serde_json::from_value(json!({
        "name": "Pods",
        "sources": {"pods": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "table", "from": "pods | .json", "columns": ["name", "ready", "message"]}},
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::default());
    let mut data = IndexMap::new();
    data.insert(
        "pods".to_string(),
        json!({"json": [{"name": "web-6b94ff9fbd-7b6cm", "ready": "1/1", "message": "answers every request within 20 ms"}]}),
    );
    screen.set_snapshot(data);
    render(width, 8, |f| screen.render(f)).to_string()
}

#[test]
fn view_table_gives_long_cells_the_space_that_short_ones_leave() {
    let shown = pods_table(64);
    assert!(shown.contains("web-6b94ff9fbd-7b6cm"), "{shown}");
    assert!(
        shown.contains("answers every request within 20 ms"),
        "{shown}"
    );
}

#[test]
fn view_table_marks_cells_that_are_cut() {
    let shown = pods_table(50);
    assert!(shown.contains("answers every reques…│"), "{shown}");
}

/// A sorted, filterable table of jobs, each with a start in seconds ago.
fn jobs_screen(jobs: serde_json::Value, sort: &str) -> ViewScreen {
    let view: View = serde_json::from_value(json!({
        "name": "Jobs",
        "sources": {"jobs": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": {"type": "table", "from": "jobs", "filter": true, "sort": sort, "columns": [
            "name",
            {"name": "started", "show": "age"},
            {"name": "memory", "show": "size"},
            {"name": "state", "show": "status"},
        ]}},
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::default());
    screen.set_snapshot(IndexMap::from([("jobs".to_string(), jobs)]));
    screen
}

/// This many seconds ago, and a bit, so that the test may take its time.
fn ago(seconds: u64) -> u64 {
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    now.as_secs() - seconds - 60
}

fn jobs() -> serde_json::Value {
    json!([
        {"name": "backup", "started": ago(3 * 86400), "memory": 1_400_000_000, "state": "failed"},
        {"name": "import", "started": ago(2 * 3600), "memory": 900, "state": "running"},
        {"name": "export", "started": null, "memory": 20_000_000, "state": "failed"},
    ])
}

/// The rows of the table, top to bottom, by the names in the first column.
fn job_order(shown: &str) -> Vec<&str> {
    let lines = shown.lines().skip(2);
    let names = lines.filter_map(|line| line.strip_prefix('│')?.split_whitespace().next());
    names.take_while(|name| *name != "│").collect()
}

#[test]
fn view_table_shows_ages_and_sizes() {
    let mut screen = jobs_screen(jobs(), "name");
    let shown = render(60, 8, |f| screen.render(f));
    let backup = shown.lines().find(|l| l.contains("backup")).unwrap();
    assert!(backup.contains(" 3d "), "{shown}");
    assert!(backup.contains(" 1.4 GB "), "{shown}");
}

#[test]
fn view_table_sorts_by_age_and_not_by_its_text() {
    // As text, "2h" comes before "3d", but "10m" and "9d" would not.
    let mut jobs = jobs();
    jobs[0]["started"] = json!(ago(9 * 86400));
    jobs[1]["started"] = json!(ago(10 * 60));
    let shown = render(60, 8, |f| jobs_screen(jobs, "started").render(f));
    // The one without a time comes last.
    assert_eq!(job_order(&shown), ["import", "backup", "export"], "{shown}");
}

#[test]
fn view_table_sorts_sizes_by_their_bytes() {
    let shown = render(60, 8, |f| jobs_screen(jobs(), "memory").render(f));
    assert_eq!(job_order(&shown), ["import", "export", "backup"], "{shown}");
}

#[test]
fn view_table_colors_a_status_except_on_the_selected_row() {
    use ratatui::style::Color;
    let mut screen = jobs_screen(jobs(), "name");
    let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
    terminal.draw(|f| screen.render(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let color_of = |row: u16| {
        let line: Vec<&str> = (0..60).map(|x| buffer[(x, row)].symbol()).collect();
        let start = line.concat().replace('│', "|").find("failed").unwrap();
        buffer[(start as u16, row)].fg
    };
    // Its colors are swapped, and white on yellow, for one, is unreadable.
    assert_eq!(color_of(2), Color::Reset);
    assert_eq!(color_of(3), Color::Red);
}

#[test]
fn view_filter_finds_what_is_shown() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let mut screen = jobs_screen(jobs(), "name");
    let _ = render(60, 8, |f| screen.render(f));
    for key in "/1.4 g".chars() {
        let _ = screen.on_key(KeyEvent::from(KeyCode::Char(key)));
    }
    let shown = render(60, 8, |f| screen.render(f));
    assert_eq!(job_order(&shown), ["backup"], "{shown}");
}

#[test]
fn view_table_sorts_numbers_mixed_with_text() {
    // "9" < "10" as numbers, and "10" < "1a" < "9" as text: a circle.
    let names = ["9", "10", "1a"].iter().cycle().take(60);
    let jobs: Vec<_> = names.map(|name| json!({"name": name})).collect();
    let shown = render(60, 70, |f| jobs_screen(json!(jobs), "name").render(f));
    let mut order = job_order(&shown);
    order.dedup();
    assert_eq!(order, ["9", "10", "1a"], "{shown}");
}

/// Tables, one above the other, of rows with a number `n` in the only column.
fn highlighted_tables(count: usize, when: &str, rows: &serde_json::Value) -> ViewScreen {
    let table = json!({"widget": {"type": "table", "from": "rows", "filter": true, "columns": ["n"],
        "highlight": {"when": when, "style": "warn"}}});
    let view: View = serde_json::from_value(json!({
        "name": "Rows",
        "sources": {"rows": {"exec": {"cmd": ["true"]}}},
        "layout": {"direction": "vertical", "children": vec![table; count]},
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::default());
    screen.set_snapshot(IndexMap::from([("rows".to_string(), rows.clone())]));
    screen
}

/// A table of the numbers 0 to 99, with every third one highlighted.
fn hundred_rows() -> ViewScreen {
    let rows: Vec<_> = (0..100).map(|n| json!({"n": n})).collect();
    highlighted_tables(1, ".n % 3 == 0", &json!(rows))
}

/// The highlighted rows on the screen, top to bottom. One table of this
/// height has room for five rows.
fn highlighted(screen: &mut ViewScreen, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(30, height)).unwrap();
    terminal.draw(|f| screen.render(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let warn = crate::theme::token_style("warn").fg.unwrap();
    let rows = (0..height).filter(|y| buffer[(1, *y)].fg == warn);
    let texts = rows.map(|y| (1..29).map(|x| buffer[(x, y)].symbol()).collect::<String>());
    texts.map(|text| text.trim().to_string()).collect()
}

fn press(screen: &mut ViewScreen, keys: &str) {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    for key in keys.chars() {
        let _ = screen.on_key(KeyEvent::from(KeyCode::Char(key)));
    }
}

#[test]
fn view_highlights_rows_after_scrolling_down_and_back_up() {
    let mut screen = hundred_rows();
    assert_eq!(highlighted(&mut screen, 8), ["0", "3"]);
    press(&mut screen, &"j".repeat(50)); // 46 to 50
    assert_eq!(highlighted(&mut screen, 8), ["48"]);
    press(&mut screen, "kkkk"); // The same rows, with the first one selected.
    assert_eq!(highlighted(&mut screen, 8), ["48"]);
    press(&mut screen, &"k".repeat(10)); // 36 to 40
    assert_eq!(highlighted(&mut screen, 8), ["36", "39"]);
}

#[test]
fn view_highlights_rows_at_the_end_of_a_long_table() {
    let mut screen = hundred_rows();
    highlighted(&mut screen, 8);
    press(&mut screen, &"j".repeat(120)); // 95 to 99
    assert_eq!(highlighted(&mut screen, 8), ["96", "99"]);
}

#[test]
fn view_highlights_sorted_rows_by_their_own_values() {
    let mut screen = hundred_rows();
    highlighted(&mut screen, 8);
    press(&mut screen, "sS"); // 99 down to 95
    assert_eq!(highlighted(&mut screen, 8), ["99", "96"]);
}

#[test]
fn view_highlights_filtered_rows_by_their_own_values() {
    let mut screen = hundred_rows();
    highlighted(&mut screen, 8);
    press(&mut screen, "/7"); // 7, 17, 27, 37, 47
    assert_eq!(highlighted(&mut screen, 8), ["27"]);
}

#[test]
fn view_highlights_other_rows_when_the_condition_fails_on_one() {
    let bad = json!({"ok": false});
    let rows = json!([{"n": 1, "state": bad}, {"n": 2}, {"n": 3, "state": bad}]);
    let mut screen = highlighted_tables(1, ".state.ok == false", &rows);
    assert_eq!(highlighted(&mut screen, 8), ["1", "3"]);
}

#[test]
fn view_highlights_rows_of_every_table() {
    let rows = json!([{"n": 1}, {"n": 2}, {"n": 3}]);
    let mut screen = highlighted_tables(2, ".n == 3", &rows);
    assert_eq!(highlighted(&mut screen, 16), ["3", "3"]);
}

#[test]
fn addresses_in_every_panel_of_a_view_are_links() {
    let view: View = serde_json::from_value(json!({
        "name": "Links",
        "sources": {"rows": {"exec": {"cmd": ["true"]}}, "log": {"exec": {"cmd": ["true"]}}},
        "layout": {"direction": "vertical", "children": [
            {"widget": {"type": "table", "from": "rows", "columns": ["name", "url"]}},
            {"widget": {"type": "keyvalue", "from": "rows | .[$selected]"}},
            {"widget": {"type": "log", "from": "log"}},
        ]},
    }))
    .unwrap();
    let mut screen = ViewScreen::new(view, &Redactor::default());
    screen.set_snapshot(IndexMap::from([
        (
            "rows".to_string(),
            json!([{"name": "web", "url": "https://a.example/web"}]),
        ),
        (
            "log".to_string(),
            json!("INFO see https://a.example/runs/7, then wait"),
        ),
    ]));
    let mut app = super::headless_only_tests::app();
    app.screens.push(Screen::View(Box::new(screen)));
    let shown = render(60, 15, |f| super::render(&mut app, f));
    let links = shown.split("\x1b]8;id=url;").skip(1);
    let links = links.filter_map(|link| Some(link.split_once('\x1b')?.0));
    let wanted = [
        "https://a.example/web",
        "https://a.example/web",
        "https://a.example/runs/7",
    ];
    assert_eq!(links.collect::<Vec<_>>(), wanted, "{shown}");
}

#[test]
fn key_bar_names_only_the_keys_that_still_do_what_it_says() {
    let bar = |keys: &[&str]| {
        let actions = keys.iter().map(|key| json!({"key": key, "run": "mine"}));
        let view = json!({
            "name": "Keys",
            "sources": {"rows": {"exec": {"cmd": ["true"]}}},
            "layout": {"widget": {"type": "table", "from": "rows", "columns": ["n"], "filter": true}},
            "actions": actions.collect::<Vec<_>>(),
        });
        let view = serde_json::from_value(view).unwrap();
        let mut screen = ViewScreen::new(view, &Redactor::default());
        let rows = [("rows".to_string(), json!([{"n": 1}]))];
        screen.set_snapshot(rows.into_iter().collect());
        // The table is known after the first drawing.
        render(100, 10, |f| screen.render(f));
        let shown = render(100, 10, |f| screen.render(f));
        shown.trim_end().lines().last().unwrap().trim().to_string()
    };
    let always = "? keys   esc back   jk move";
    assert_eq!(
        bar(&[]),
        format!("{always}   r refresh   / filter   s/S sort")
    );
    assert_eq!(
        bar(&["r"]),
        format!("{always}   / filter   s/S sort   r mine")
    );
    assert_eq!(
        bar(&["/"]),
        format!("{always}   r refresh   s/S sort   / mine")
    );
    assert_eq!(
        bar(&["s"]),
        format!("{always}   r refresh   / filter   s mine")
    );
    assert_eq!(
        bar(&["S"]),
        format!("{always}   r refresh   / filter   s sort   S mine")
    );
}
