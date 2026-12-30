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

#[test]
fn every_deck_it_opens_from_a_copy_of_the_repository_is_valid() {
    let page = page();
    let decks = all_between(&page, "--deck consolier/", '\n');
    assert!(!decks.is_empty());
    for deck in decks {
        let outcome = consolier::validate_deck(&repo().join(deck), None);
        let outcome = outcome.unwrap_or_else(|e| panic!("{deck}: {e}"));
        let errors: Vec<_> = outcome.errors().collect();
        assert!(errors.is_empty(), "{deck}: {errors:?}");
    }
}

#[test]
fn every_template_it_names_makes_a_deck() {
    let dir = std::env::temp_dir().join(format!("consolier-gallery-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let page = page();
    let commands = all_between(&page, "\nconsolier deck new ", '\n');
    assert!(!commands.is_empty());
    for command in commands {
        let out = Command::new(env!("CARGO_BIN_EXE_consolier"))
            .args(["deck", "new"])
            .args(command.split_whitespace())
            .current_dir(&dir)
            .env("HOME", &dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_web_book_and_the_readme_lead_to_it() {
    let summary = std::fs::read_to_string(repo().join("docs/SUMMARY.md")).unwrap();
    let readme = std::fs::read_to_string(repo().join("README.md")).unwrap();
    assert!(summary.contains("](GALLERY.md)"));
    assert!(readme.contains("](docs/GALLERY.md)"));
}
