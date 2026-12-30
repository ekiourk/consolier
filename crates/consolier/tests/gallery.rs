//! The gallery shows every deck in `decks/`, with commands and pictures that
//! are really there.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DECKS: &str = "https://github.com/ekiourk/consolier/tree/master/decks/";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn page() -> String {
    std::fs::read_to_string(repo().join("docs/GALLERY.md")).expect("the gallery")
}

/// What follows each `start` in a text, up to `end`.
fn all_between<'a>(text: &'a str, start: &str, end: char) -> Vec<&'a str> {
    let found = text.split(start).skip(1);
    found.map(|rest| rest.split(end).next().unwrap()).collect()
}

fn files(dir: &str) -> BTreeSet<String> {
    let entries = std::fs::read_dir(repo().join(dir)).expect(dir);
    let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
    names.collect()
}

#[test]
fn every_deck_has_one_entry() {
    let page = page();
    let entries = page.split("\n## ").skip(1);
    let decks: Vec<String> = entries
        .map(|entry| match all_between(entry, DECKS, ')')[..] {
            [deck] => deck.to_string(),
            ref other => panic!("one deck per entry, not {other:?}: {entry}"),
        })
        .collect();
    let shown: BTreeSet<String> = decks.iter().cloned().collect();
    assert_eq!(shown.len(), decks.len(), "{decks:?}");
    assert_eq!(shown, files("decks"));
}

#[test]
fn every_picture_exists_and_is_used() {
    let readme = std::fs::read_to_string(repo().join("README.md")).unwrap();
    let page = page();
    let mut used: BTreeSet<String> = BTreeSet::new();
    used.extend(
        all_between(&page, "](images/", ')')
            .iter()
            .map(|s| s.to_string()),
    );
    used.extend(
        all_between(&readme, "](docs/images/", ')')
            .iter()
            .map(|s| s.to_string()),
    );
    assert_eq!(used, files("docs/images"));
}

#[test]
fn every_entry_has_a_picture_that_can_be_made_again() {
    let page = page();
    let tapes = files("scripts/pictures");
    for entry in page.split("\n## ").skip(1) {
        let deck = all_between(entry, DECKS, ')')[0];
        let pictures = all_between(entry, "](images/", '.');
        assert_eq!(pictures, [deck], "the picture of {deck}");
        assert!(tapes.contains(&format!("{deck}.tape")), "{deck}");
    }
}

/// A directory of its own for the program, removed at the end.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        let name = format!("consolier-gallery-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    fn consolier(&self, args: &[&str]) {
        let out = Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_command_works() {
    let home = Home::new();
    for entry in page().split("\n## ").skip(1) {
        let blocks = entry.split("```sh\n").skip(1);
        let lines = blocks.flat_map(|b| b.split("```").next().unwrap().lines());
        let mut opened = 0;
        for line in lines {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                ["git", "clone", "https://github.com/ekiourk/consolier"] => {}
                // The screen itself needs a terminal.
                ["consolier", "demo"] => home.consolier(&["demo", "--help"]),
                ["consolier", "deck", "new", name, "--template", template] => {
                    home.consolier(&["deck", "new", name, "--template", template]);
                    continue;
                }
                ["consolier", "--deck", deck] => {
                    let dir = match deck.strip_prefix("consolier/") {
                        Some(in_repo) => repo().join(in_repo),
                        None => home.0.join(deck),
                    };
                    home.consolier(&["validate", "--deck", dir.to_str().unwrap()]);
                }
                _ => panic!("not a known command: {line:?}"),
            }
            opened += usize::from(words[0] == "consolier");
        }
        assert_eq!(opened, 1, "one command opens the deck: {entry}");
    }
}

#[test]
fn the_web_book_and_the_readme_lead_to_it() {
    let summary = std::fs::read_to_string(repo().join("docs/SUMMARY.md")).unwrap();
    let readme = std::fs::read_to_string(repo().join("README.md")).unwrap();
    assert!(summary.contains("](GALLERY.md)"));
    assert!(readme.contains("](docs/GALLERY.md)"));
}
