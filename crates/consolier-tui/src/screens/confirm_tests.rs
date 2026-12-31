//! An action of a view that asks before it runs its procedure.

use consolier_core::{Redactor, Registry};
use consolier_spec::{Deck, LoadedSection};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use super::snapshot_tests::render;
use super::view::ViewScreen;
use crate::app::{App, Screen};

/// On a view whose action `x` runs the procedure `go`.
fn view(confirm: Value, procedure: Value) -> App {
    let mut go = json!({"name": "go", "steps": [{"assert": "true"}]});
    let go_fields = go.as_object_mut().unwrap();
    go_fields.extend(procedure.as_object().unwrap().clone());
    let section = json!({
        "section": "S",
        "views": [{
            "name": "V",
            "sources": {"a": {"exec": {"cmd": ["true"]}}},
            "layout": {"widget": {"type": "log", "from": "a"}},
            "actions": [{"key": "x", "run": "go", "confirm": confirm}],
        }],
        "procedures": [go],
    });
    let deck = Deck {
        root: "/dev/null".into(),
        meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
        sections: vec![LoadedSection {
            file: "s.yaml".into(),
            section: serde_json::from_value(section).unwrap(),
        }],
    };
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let redact = Redactor::default();
    let logs = Default::default();
    let mut app = App::new(deck, json!({}), Registry::default(), redact, logs, events);
    let view = app.find_view("V").unwrap().clone();
    let screen = ViewScreen::new(view, &Redactor::default());
    app.screens.push(Screen::View(Box::new(screen)));
    app
}

fn with_a_param() -> Value {
    json!({"params": [{"name": "unit", "default": "a"}]})
}

/// What is there after each key: the question, or else the screen.
fn after(app: &mut App, keys: &[KeyCode]) -> Vec<&'static str> {
    let mut seen = Vec::new();
    for key in keys {
        app.on_key(KeyEvent::from(*key));
        seen.push(match (&app.confirm, app.screens.last()) {
            (Some(_), _) => "question",
            (None, Some(Screen::View(_))) => "view",
            (None, Some(Screen::Form(_))) => "form",
            (None, Some(Screen::Run(..))) => "run",
            _ => "something else",
        });
    }
    seen
}

const X: KeyCode = KeyCode::Char('x');
const Y: KeyCode = KeyCode::Char('y');
const N: KeyCode = KeyCode::Char('n');

#[tokio::test]
async fn action_with_confirm_asks_before_it_runs() {
    let mut app = view(json!(true), json!({}));
    assert_eq!(after(&mut app, &[X]), ["question"]);
    let shown = render(80, 12, |f| super::render(&mut app, f));
    assert!(shown.contains("Run go?"), "{shown}");
    assert_eq!(after(&mut app, &[Y]), ["run"]);
}

#[tokio::test]
async fn action_with_confirm_asks_after_the_form() {
    let mut app = view(json!(true), with_a_param());
    let keys = [X, KeyCode::Enter, Y];
    assert_eq!(after(&mut app, &keys), ["form", "question", "run"]);
}

#[tokio::test]
async fn answering_no_runs_nothing() {
    let mut app = view(json!(true), json!({}));
    assert_eq!(after(&mut app, &[X, N]), ["question", "view"]);

    let mut app = view(json!(true), with_a_param());
    let keys = [X, KeyCode::Enter, N];
    assert_eq!(after(&mut app, &keys), ["form", "question", "form"]);
}

#[tokio::test]
async fn enter_does_not_answer_yes() {
    // It is what submits the form, so it may come twice.
    let mut app = view(json!(true), with_a_param());
    let keys = [X, KeyCode::Enter, KeyCode::Enter];
    assert_eq!(after(&mut app, &keys), ["form", "question", "form"]);
}

#[tokio::test]
async fn opening_the_palette_does_not_leave_the_question_open() {
    let mut app = view(json!(true), json!({}));
    assert_eq!(after(&mut app, &[X]), ["question"]);
    app.on_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    assert!(app.confirm.is_none() && app.palette.is_none());
    assert_eq!(after(&mut app, &[Y]), ["view"]);
}

#[tokio::test]
async fn destructive_procedure_asks_once_whatever_the_action_says() {
    for confirm in [json!(true), json!(false), json!(null)] {
        let mut app = view(confirm, json!({"destructive": true}));
        assert_eq!(after(&mut app, &[X, Y]), ["question", "run"]);
    }
}

#[tokio::test]
async fn action_without_confirm_runs_at_once() {
    for confirm in [json!(false), json!(null)] {
        let mut app = view(confirm, json!({}));
        assert_eq!(after(&mut app, &[X]), ["run"]);
    }
}
