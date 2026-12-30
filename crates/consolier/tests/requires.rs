//! What happens on a machine that misses something a deck `requires`.

#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

/// A deck in a folder of its own, which is also the home folder.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str, requires: &str, of_the_procedure: &str) -> Fixture {
        let id = std::process::id();
        let root = std::env::temp_dir().join(format!("consolier-requires-cli-{id}-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let deck = format!("name: t\nrequires: {requires}\n");
        std::fs::write(root.join("deck.yaml"), deck).unwrap();
        let section = format!(
            "section: S\nprocedures:\n  - name: p\n    doc: d\n    requires: {of_the_procedure}\n    \
             steps: [{{exec: {{cmd: [/bin/sh, -c, ': > \"$HOME/ran\"']}}}}]\n"
        );
        std::fs::write(root.join("s.yaml"), section).unwrap();
        Fixture(root)
    }

    fn consolier(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(args)
            .arg("--deck")
            .arg(&self.0)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", "/nonexistent")
            .env("THERE", "hunter2")
            .output()
            .unwrap()
    }

    fn ran(&self) -> bool {
        self.0.join("ran").exists()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(output: &Output) -> String {
    let both = [&output.stdout[..], &output.stderr[..]].concat();
    String::from_utf8(both).unwrap()
}

const MISSING: &str = "{commands: [no-such-tool], env: [THERE, GONE], plugins: [nope]}";
const NEEDS: &str = "needs the command \"no-such-tool\", which was not found; the variable \
                     \"GONE\", which is not set; the plugin \"nope\", which is not installed \
                     (`consolier plugin install nope`)";

#[test]
fn deck_that_misses_something_is_refused() {
    let fixture = Fixture::new("deck", MISSING, "{}");
    for args in [
        &["run", "p"][..],
        &["run", "--section", "S"],
        &["view", "v"],
        &[],
    ] {
        let output = fixture.consolier(args);
        assert_eq!(
            output.status.code(),
            Some(64),
            "{args:?}: {}",
            text(&output)
        );
        let expected = format!("error: this deck {NEEDS}\n");
        assert_eq!(text(&output), expected, "{args:?}");
    }
    assert!(!fixture.ran());
}

#[test]
fn deck_that_misses_something_can_be_validated() {
    let output = Fixture::new("validate", MISSING, MISSING).consolier(&["validate"]);
    assert!(output.status.success(), "{}", text(&output));
}

#[test]
fn procedure_that_misses_something_is_skipped() {
    let fixture = Fixture::new("procedure", "{}", MISSING);
    let output = fixture.consolier(&["run", "p"]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output));
    assert_eq!(text(&output).matches(NEEDS).count(), 1, "{}", text(&output));
    assert!(!fixture.ran());
}

#[test]
fn deck_with_all_it_requires_runs() {
    let there = "{commands: [/bin/sh], env: [THERE]}";
    let fixture = Fixture::new("there", there, there);
    let output = fixture.consolier(&["run", "p"]);
    assert!(
        output.status.success() && fixture.ran(),
        "{}",
        text(&output)
    );
}

#[test]
fn reports_of_a_section_say_the_reason_once() {
    let fixture = Fixture::new("reports", "{}", MISSING);
    let section = fixture.0.join("s.yaml");
    let text = std::fs::read_to_string(&section).unwrap();
    let two_steps = text.replace("steps: [", "steps: [{exec: {cmd: [/bin/sh, -c, a]}}, ");
    assert_ne!(two_steps, text);
    std::fs::write(&section, two_steps).unwrap();
    let (junit, markdown) = (fixture.0.join("r.xml"), fixture.0.join("r.md"));
    let files = [junit.to_str().unwrap(), markdown.to_str().unwrap()];
    fixture.consolier(&[
        "run",
        "--section",
        "S",
        "--junit",
        files[0],
        "--md",
        files[1],
    ]);
    let junit = std::fs::read_to_string(junit).unwrap();
    assert_eq!(junit.matches("no-such-tool").count(), 1, "{junit}");
    let markdown = std::fs::read_to_string(markdown).unwrap();
    // The table of the section comes before that of each procedure.
    let (summary, _) = markdown.split_once("---\n\n").unwrap();
    assert_eq!(summary.matches("no-such-tool").count(), 1, "{summary}");
}

#[test]
fn section_run_says_why_a_procedure_is_skipped() {
    let output = Fixture::new("section", "{}", MISSING).consolier(&["run", "--section", "S"]);
    let expected = format!("   SKIP — {NEEDS}\n");
    assert!(text(&output).contains(&expected), "{}", text(&output));
}

/// What `doctor` says about requirements.
fn doctor(name: &str, requires: &str, of_the_procedure: &str) -> Vec<String> {
    let output = Fixture::new(name, requires, of_the_procedure).consolier(&["doctor"]);
    // It informs; it does not judge.
    assert!(output.status.success(), "{}", text(&output));
    let text = text(&output);
    let lines = text
        .lines()
        .filter_map(|line| line.strip_prefix("requires: "));
    lines.map(String::from).collect()
}

#[test]
fn doctor_names_what_the_deck_misses() {
    let expected = format!("this deck {NEEDS}; it does not open here");
    assert_eq!(doctor("doctor-deck", MISSING, "{}"), [expected]);
}

#[test]
fn doctor_names_the_procedures_that_would_be_skipped() {
    let expected = format!("procedure p {NEEDS}; it is skipped here");
    assert_eq!(doctor("doctor-procedure", "{}", MISSING), [expected]);
}

#[test]
fn doctor_names_the_deck_before_its_procedures() {
    let tool = "{commands: [no-such-tool]}";
    let needs = "needs the command \"no-such-tool\", which was not found";
    let expected = [
        format!("this deck {needs}; it does not open here"),
        format!("procedure p {needs}; it is skipped here"),
    ];
    assert_eq!(doctor("doctor-both", tool, tool), expected);
}

#[test]
fn doctor_says_so_if_nothing_is_missing() {
    let there = "{commands: [/bin/sh], env: [THERE]}";
    assert_eq!(doctor("doctor-there", there, there), ["nothing is missing"]);
}
