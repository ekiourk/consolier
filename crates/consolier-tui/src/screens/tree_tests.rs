//! Folding the branches of a tree on the run screen.

use ratatui::crossterm::event::KeyCode;
use serde_json::{Value, json};

use super::run_tests::{Run, assert_shows, ok};

const FOLD: KeyCode = KeyCode::Enter;
const DOWN: KeyCode = KeyCode::Char('j');

/// A step whose result is declared as a tree.
fn tree(value: Value) -> Run {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let output = json!([{"widget": "tree", "from": "s | .json"}]);
    Run::new(steps, output, &[], &[ok(json!({"json": value}))])
}

fn two_branches() -> Run {
    tree(json!({"a": {"x": 1, "y": 2}, "b": {"z": 3}}))
}

#[test]
fn enter_folds_the_selected_branch() {
    let mut run = two_branches().press(&[FOLD]);
    assert_shows(&mut run, &["│▸ a (2)", "│▾ b", "│  z: 3"]);
    assert!(!run.shown().contains("x: 1"));
}

#[test]
fn enter_unfolds_a_folded_branch() {
    let mut run = two_branches().press(&[FOLD, FOLD]);
    assert_shows(&mut run, &["│▾ a", "│  x: 1"]);
}

#[test]
fn hidden_lines_are_skipped_by_the_selection() {
    let mut run = two_branches().press(&[FOLD, DOWN, FOLD]);
    assert_shows(&mut run, &["│▸ a (2)", "│▸ b (1)"]);
}

#[test]
fn enter_on_a_value_changes_nothing() {
    let before = two_branches().press(&[DOWN]).shown();
    let after = two_branches().press(&[DOWN, FOLD]).shown();
    assert_eq!(before, after);
}

#[test]
fn inner_branch_stays_folded_when_the_outer_one_is_reopened() {
    let run = tree(json!({"a": {"b": {"c": 1}}}));
    let mut run = run.press(&[DOWN, FOLD, KeyCode::Char('g'), FOLD, FOLD]);
    assert_shows(&mut run, &["│▾ a", "│  ▸ b (1)"]);
}

#[test]
fn step_result_can_be_folded() {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let result = json!({"status": 200, "json": {"a": {"b": {"c": 1}}}});
    let mut run = Run::new(steps, json!([]), &[], &[ok(result)]).press(&[FOLD]);
    assert_shows(&mut run, &["│▸ a (1)", "enter fold"]);
}

#[test]
fn large_tree_starts_with_two_levels() {
    let pods: Vec<Value> = (0..100)
        .map(|n| json!({"name": n, "spec": {"node": "n1"}}))
        .collect();
    let mut run = tree(json!(pods));
    assert_shows(&mut run, &["│▾ [0]", "│  name: 0", "│  ▸ spec (1)"]);
}

#[test]
fn first_and_last_line_can_be_reached() {
    let items: Vec<Value> = (0..50).map(|n| json!(format!("item-{n}"))).collect();
    let mut run = tree(json!(items)).press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["[49]: item-49"]);
    let mut run = run.press(&[KeyCode::Char('g')]);
    assert_shows(&mut run, &["[0]: item-0"]);
}

#[test]
fn very_large_tree_says_that_it_is_cut() {
    let items: Vec<Value> = (0..20_001).map(|n| json!(n)).collect();
    let mut run = tree(json!(items)).press(&[KeyCode::Char('G')]);
    assert_shows(&mut run, &["[19999]: 19999", "… (the rest is left out)"]);
}

#[test]
fn empty_branch_cannot_be_folded() {
    let mut run = tree(json!({"list": [], "map": {}, "n": 1}));
    assert_shows(&mut run, &["│list: []", "│map: {}"]);
}

#[test]
fn hint_is_only_shown_for_a_tree() {
    let steps = json!([{"id": "s", "http": {"url": "http://host"}}]);
    let mut run = Run::new(steps, json!([]), &[], &[ok(json!({"a": 1}))]);
    assert!(!run.shown().contains("enter fold"));
}

#[test]
fn branch_without_a_name_is_still_a_branch() {
    let mut run = tree(json!({"": {"x": 1}}));
    assert_shows(&mut run, &["│▾ ", "│  x: 1"]);
    assert!(!run.shown().contains(r#"{"x""#), "{}", run.shown());
}
