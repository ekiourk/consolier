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
const NEEDS: &str = "needs the command \"no-such-tool\", which is not installed; the variable \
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
