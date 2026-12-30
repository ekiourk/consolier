//! The demo deck shows every feature that needs no server, and works anywhere.
//! `consolier demo` opens it, and `deck new --template demo` copies it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use consolier_core::{Redactor, Report, RunOptions, Verdict, run_procedure};
use consolier_spec::{Deck, OUTPUT_WIDGETS, Procedure};
use serde_json::{Value, json};

type Params = &'static [(&'static str, &'static str)];

/// How every procedure is meant to end, with the values its form requires.
const OUTCOMES: &[(&str, Verdict, Params)] = &[
    ("shapes", Verdict::Ok, &[]),
    ("daily-report", Verdict::Ok, &[]),
    ("inspect-order", Verdict::Ok, &[]),
    ("long-output", Verdict::Ok, &[]),
    ("service-logs", Verdict::Ok, &[("service", "web")]),
    (
        "place-order",
        Verdict::Ok,
        &[("customer", "ada"), ("token", TOKEN)],
    ),
    ("all-good", Verdict::Ok, &[]),
    ("warning", Verdict::Warn, &[]),
    ("failure", Verdict::Fail, &[]),
    ("broken-check", Verdict::Error, &[]),
    ("only-in-production", Verdict::Skip, &[]),
    ("too-slow", Verdict::Error, &[]),
    ("retry", Verdict::Ok, &[]),
    ("for-each", Verdict::Ok, &[]),
    ("restart-service", Verdict::Ok, &[("service", "web")]),
    ("nightly-check", Verdict::Ok, &[]),
];

const TOKEN: &str = "tok-12345";

fn deck() -> Deck {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/demo");
    consolier::validate_deck(&dir, None)
        .expect("deck loads")
        .deck
}

fn procedures(deck: &Deck) -> Vec<&Procedure> {
    let sections = deck.sections.iter();
    sections.flat_map(|s| &s.section.procedures).collect()
}

async fn run(deck: &Deck, name: &str, params: &[(&str, &str)]) -> Report {
    let procedure = consolier::find_procedure(deck, name).expect(name);
    let given = params.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    let params = consolier::build_params(procedure, &given.collect::<Vec<_>>()).unwrap();
    let options = RunOptions {
        profile: json!({}),
        params,
        events: None,
        cancel: Default::default(),
        redact: Redactor::default(),
    };
    let registry = consolier_connectors::builtin_registry();
    run_procedure(&registry, deck, procedure, options).await
}

/// Every string found under `key`, at any depth.
fn values_of(key: &str, value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                match value.as_str() {
                    Some(text) if name == key => {
                        found.insert(text.to_string());
                    }
                    _ => values_of(key, value, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| values_of(key, v, found)),
        _ => {}
    }
}

#[test]
fn demo_deck_has_no_errors_or_warnings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/demo");
    let outcome = consolier::validate_deck(&dir, None).expect("deck loads");
    let found: Vec<String> = outcome.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn every_widget_is_shown_in_a_view() {
    let schema = serde_json::to_value(consolier_spec::section_schema()).unwrap();
    let mut wanted = BTreeSet::new();
    values_of("const", &schema["$defs"]["Widget"], &mut wanted);
    assert!(
        wanted.contains("table"),
        "the schema has changed: {wanted:?}"
    );

    let mut shown = BTreeSet::new();
    for section in deck().sections {
        for view in section.section.views {
            let layout = serde_json::to_value(view.layout).unwrap();
            values_of("type", &layout, &mut shown);
        }
    }
    assert_eq!(shown, wanted);
}

#[test]
fn every_way_to_show_a_column_is_shown() {
    let schema = serde_json::to_value(consolier_spec::section_schema()).unwrap();
    let mut wanted = BTreeSet::new();
    values_of("const", &schema["$defs"]["Show"], &mut wanted);
    assert!(wanted.contains("age"), "the schema has changed: {wanted:?}");

    let mut shown = BTreeSet::new();
    for section in deck().sections {
        for view in section.section.views {
            values_of("show", &json!(view.layout), &mut shown);
        }
    }
    assert_eq!(shown, wanted);
}

#[test]
fn every_output_widget_is_shown() {
    let deck = deck();
    let outputs = procedures(&deck).into_iter().flat_map(|p| &p.output);
    let shown: BTreeSet<&str> = outputs.map(|o| o.widget.as_str()).collect();
    assert_eq!(shown, OUTPUT_WIDGETS.iter().copied().collect());
}

#[test]
fn every_input_type_is_in_a_form() {
    let schema = serde_json::to_value(consolier_spec::section_schema()).unwrap();
    let kinds = schema["$defs"]["ParamType"]["enum"].as_array();
    let kinds = kinds.expect("the schema has changed").iter();
    let wanted: BTreeSet<&str> = kinds.filter_map(Value::as_str).collect();
    let deck = deck();
    let params = procedures(&deck).into_iter().flat_map(|p| &p.params);
    let shown: Vec<Value> = params
        .map(|p| serde_json::to_value(p.kind).unwrap())
        .collect();
    assert_eq!(
        shown
            .iter()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>(),
        wanted
    );
}

#[test]
fn procedure_features_are_shown() {
    let deck = deck();
    let all = procedures(&deck);
    assert!(all.iter().any(|p| p.destructive));
    assert!(all.iter().any(|p| p.headless_only));
    assert!(
        all.iter()
            .flat_map(|p| &p.params)
            .any(|p| p.choices_from.is_some())
    );
}

#[tokio::test]
async fn every_procedure_ends_as_intended() {
    let deck = deck();
    let runs = OUTCOMES
        .iter()
        .map(|(name, _, params)| run(&deck, name, params));
    let mut ended = Vec::new();
    for run in runs {
        let report = run.await;
        ended.push((report.procedure, report.verdict));
    }
    let wanted = OUTCOMES
        .iter()
        .map(|(name, verdict, _)| (name.to_string(), *verdict));
    assert_eq!(ended, wanted.collect::<Vec<_>>());
}

#[test]
fn no_procedure_is_missing_from_the_outcomes() {
    let deck = deck();
    let all: BTreeSet<&str> = procedures(&deck).iter().map(|p| p.name.as_str()).collect();
    assert_eq!(all, OUTCOMES.iter().map(|(name, ..)| *name).collect());
}

#[tokio::test]
async fn every_view_source_works() {
    let deck = deck();
    let registry = consolier_connectors::builtin_registry();
    let mut failed = Vec::new();
    for view in deck.sections.iter().flat_map(|s| &s.section.views) {
        let data =
            consolier_core::snapshot_view(&registry, &deck, view, &json!({}), &Redactor::default())
                .await;
        let bad = data
            .into_iter()
            .filter(|(_, value)| value["success"] != true);
        failed.extend(bad.map(|(source, value)| (view.name.clone(), source, value)));
    }
    assert_eq!(failed, vec![]);
}

#[tokio::test]
async fn secret_is_masked_in_the_report() {
    let params = [("customer", "ada"), ("token", TOKEN)];
    let report = run(&deck(), "place-order", &params).await;
    let shown = format!("{report:?}");
    assert!(shown.contains("•••"), "{shown}");
    assert!(!shown.contains(TOKEN), "{shown}");
}

fn demo_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/demo")
}

#[test]
fn built_in_deck_is_the_one_in_the_repository() {
    let built_in = consolier::templates::DEMO;
    let mut names: Vec<String> = std::fs::read_dir(demo_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut built_in_names: Vec<&str> = built_in.iter().map(|(name, _)| *name).collect();
    built_in_names.sort();
    assert_eq!(built_in_names, names);
}

#[test]
fn deck_from_memory_equals_the_one_from_disk() {
    let from_memory = consolier_spec::deck_from_files("demo", consolier::templates::DEMO).unwrap();
    let from_disk = consolier_spec::load_deck(&demo_dir()).unwrap();
    let content = |deck: &Deck| {
        let sections = deck.sections.iter().map(|s| json!(s.section));
        json!([deck.meta, sections.collect::<Vec<_>>()])
    };
    assert_eq!(content(&from_memory), content(&from_disk));
}

/// Files this test creates, in place of the user's own.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("consolier-demo-test-{id}-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    fn consolier(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env_remove("CONSOLIER_DECK")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn demo_without_a_terminal_says_what_it_needs() {
    let out = Home::new("no-terminal").consolier(&["demo"]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(64), "{error}");
    assert!(error.contains("needs a terminal"), "{error}");
}

#[test]
fn demo_template_makes_a_valid_deck() {
    let home = Home::new("template");
    let made = home.consolier(&["deck", "new", "mydeck", "--template", "demo"]);
    assert!(made.status.success(), "{made:?}");
    let checked = home.consolier(&["validate", "--deck", "mydeck"]);
    assert!(checked.status.success(), "{checked:?}");
}
