//! `?` shows the keys of the current screen in a window.

use consolier_core::{Redactor, Registry};
use consolier_spec::{Deck, LoadedSection};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use super::form::FormScreen;
use super::keys::{self, Key};
use super::run_tests::{Run, ok};
use super::snapshot_tests::render;
use super::view::ViewScreen;
use crate::app::{App, Confirm, Palette, Screen};

fn steps() -> Value {
    json!([{"id": "a", "exec": {"cmd": ["true"]}}])
}

fn section() -> Value {
    let table = json!({"type": "table", "from": "units", "columns": ["unit"], "filter": true});
    let tab =
        |name: &str| json!({"name": name, "layout": {"widget": {"type": "text", "content": name}}});
    json!({
        "section": "Host",
        "views": [{
            "name": "Units",
            "sources": {"units": {"exec": {"cmd": ["true"]}}},
            "layout": {"children": [
                {"widget": table},
                {"widget": {"type": "keyvalue", "from": "units | .[$selected]"}},
                {"widget": {"type": "tabs", "tabs": [tab("one"), tab("two")]}},
            ]},
            "actions": [
                {"key": "x", "run": "stop-unit"},
                {"key": "R", "run": "restart-unit"},
            ],
        }],
        "procedures": [
            {"name": "stop-unit", "doc": "Stop a systemd unit.\nIt may start again.",
             "destructive": true, "steps": steps()},
            {"name": "restart-unit", "steps": steps(), "params": [
                {"name": "unit", "default": "a", "choices": ["a", "b"], "type": "choice"},
                {"name": "note"},
            ]},
        ],
    })
}

/// On its home screen.
fn app() -> App {
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let deck = Deck {
        root: "/dev/null".into(),
        meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
        sections: vec![LoadedSection {
            file: "s.yaml".into(),
            section: serde_json::from_value(section()).unwrap(),
        }],
    };
    let redact = Redactor::default();
    let registry = Registry::default();
    App::new(
        deck,
        json!({}),
        registry,
        redact,
        Default::default(),
        events,
    )
}

fn view() -> App {
    let mut app = app();
    let view = app.find_view("Units").unwrap().clone();
    let mut screen = ViewScreen::new(view, &Redactor::default());
    let units = json!([{"unit": "b.service"}, {"unit": "a.service"}, {"unit": "c.service"}]);
    screen.set_snapshot([("units".to_string(), units)].into_iter().collect());
    app.screens.push(Screen::View(Box::new(screen)));
    app
}

fn form() -> App {
    let mut app = app();
    let procedure = app.find_procedure("restart-unit").unwrap().clone();
    let form = FormScreen::new(procedure, &Default::default(), &Redactor::default());
    app.screens.push(Screen::Form(form));
    app
}

fn finished_run() -> App {
    let mut app = app();
    let output = json!([{"widget": "tree", "from": "a"}, {"widget": "log", "from": "a | .rows"}]);
    let result = json!({"rows": (0..80).map(|n| format!("row {n}")).collect::<Vec<_>>()});
    let run = Run::new(steps(), output, &[], &[ok(result)]);
    let (active, _) = app.new_run();
    app.screens.push(Screen::Run(run.screen, active));
    app
}

type Make = fn() -> App;
const SCREENS: [(&str, Make); 4] = [
    ("home", app),
    ("view", view),
    ("form", form),
    ("run", finished_run),
];

fn draw(app: &mut App) -> String {
    render(100, 40, |f| super::render(app, f))
}

fn press(app: &mut App, code: KeyCode) -> String {
    app.on_key(KeyEvent::from(code));
    draw(app)
}

fn type_text(app: &mut App, text: &str) -> String {
    // As in the app, which draws before it reads a key.
    draw(app);
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
    draw(app)
}

const F1: KeyCode = KeyCode::F(1);
const WINDOW: &str = "┌ keys ";

/// The line of the window about something.
fn line<'a>(shown: &'a str, text: &str) -> &'a str {
    let mut lines = shown.lines().filter(|line| line.contains(text));
    lines
        .next()
        .unwrap_or_else(|| panic!("{text:?} is missing:\n{shown}"))
}

#[test]
fn window_opens_over_every_screen_and_closes_again() {
    for (name, make) in SCREENS {
        let mut app = make();
        let before = draw(&mut app);
        let depth = app.screens.len();
        let shown = press(&mut app, F1);
        assert!(shown.contains(WINDOW), "{name}:\n{shown}");
        // The screen is still there around it.
        assert_eq!(shown.lines().next(), before.lines().next(), "{name}");
        assert_eq!(press(&mut app, KeyCode::Esc), before, "{name}");
        assert_eq!(app.screens.len(), depth, "{name}");
        assert!(!app.quit, "{name}");
    }
}

#[test]
fn the_same_key_again_opens_the_manual_and_leads_back() {
    let mut app = view();
    let before = draw(&mut app);
    press(&mut app, KeyCode::Char('?'));
    let shown = press(&mut app, KeyCode::Char('?'));
    assert!(
        !shown.contains(WINDOW) && shown.contains("Using the TUI"),
        "{shown}"
    );
    assert_eq!(press(&mut app, KeyCode::Char('?')), before);
}

#[test]
fn actions_of_a_view_are_explained_by_their_procedures() {
    let mut app = view();
    let shown = press(&mut app, KeyCode::Char('?'));
    let action = line(&shown, "stop-unit: ");
    assert!(action.contains(" x "), "{action}");
    assert!(action.contains("Stop a systemd unit."), "{action}");
    assert!(!shown.contains("It may start again"), "{shown}");
    // This one has no description.
    assert!(line(&shown, " R ").contains("restart-unit"));
}

#[test]
fn keys_do_not_reach_the_screen_below() {
    let mut app = view();
    press(&mut app, KeyCode::Char('?'));
    let shown = type_text(&mut app, "xR/s");
    assert!(shown.contains(WINDOW), "{shown}");
    assert_eq!(app.screens.len(), 2);
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit);
}

#[test]
fn closing_it_does_not_cancel_a_run() {
    let mut app = app();
    let procedure = app.find_procedure("stop-unit").unwrap().clone();
    let screen = super::run::RunScreen::new(&procedure, json!({}), &Redactor::default());
    let (active, cancel) = app.new_run();
    app.screens.push(Screen::Run(screen, active));
    let shown = press(&mut app, KeyCode::Char('?'));
    assert!(line(&shown, " esc ").contains("Cancel"), "{shown}");
    press(&mut app, KeyCode::Esc);
    assert!(!cancel.is_cancelled());
    press(&mut app, KeyCode::Esc);
    assert!(cancel.is_cancelled());
}

#[test]
fn question_mark_is_text_where_text_is_typed() {
    let shown = type_text(&mut form(), "?");
    assert!(shown.contains("a?▌") && !shown.contains(WINDOW), "{shown}");
    let shown = press(&mut form(), F1);
    assert!(!shown.contains(" ? F1 "), "{shown}");

    let shown = type_text(&mut view(), "/?");
    assert!(shown.contains("/?▌") && !shown.contains(WINDOW), "{shown}");

    let mut app = app();
    app.palette = Some(Palette {
        input: String::new(),
        selected: 0,
    });
    let shown = type_text(&mut app, "?");
    assert!(shown.contains("› ?▌") && !shown.contains(WINDOW), "{shown}");
}

#[test]
fn question_mark_does_not_run_what_waits_for_an_answer() {
    let mut app = app();
    app.confirm = Some(Confirm {
        message: "Sure?".into(),
        procedure: "stop-unit".into(),
        params: json!({}),
    });
    let shown = press(&mut app, KeyCode::Char('?'));
    assert!(app.confirm.is_none() && app.screens.len() == 1, "{shown}");
    assert!(!shown.contains("Sure?"), "{shown}");
}

#[test]
fn filter_being_typed_has_its_own_keys() {
    let mut app = view();
    type_text(&mut app, "/a");
    let shown = press(&mut app, F1);
    assert!(line(&shown, " enter ").contains("Keep"), "{shown}");
    assert!(!shown.contains("stop-unit: "), "{shown}");
}

#[test]
fn small_window_scrolls_to_its_end() {
    let mut app = view();
    let small = |app: &mut App| render(40, 8, |f| super::render(app, f));
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    let start = small(&mut app);
    assert!(!start.contains("ctrl+c"), "{start}");
    let mut end = start.clone();
    for _ in 0..200 {
        app.on_key(KeyEvent::from(KeyCode::Char('j')));
        end = small(&mut app);
    }
    assert!(end.contains("ctrl+c"), "{end}");
    // Scrolling too far is not remembered.
    app.on_key(KeyEvent::from(KeyCode::Char('k')));
    assert_ne!(small(&mut app), end);
    app.on_key(KeyEvent::from(KeyCode::Char('g')));
    assert_eq!(small(&mut app), start);
}

#[test]
fn window_fits_any_terminal() {
    let mut app = view();
    app.on_key(KeyEvent::from(KeyCode::Char('?')));
    for width in 0..30 {
        for height in 0..12 {
            render(width, height, |f| super::render(&mut app, f));
        }
    }
}

#[test]
fn bar_starts_with_the_key_that_explains_the_others() {
    for (name, make) in SCREENS {
        let shown = draw(&mut make());
        let bar = shown.trim_end().lines().last().unwrap();
        let key = if name == "form" { "F1" } else { "?" };
        assert!(bar.starts_with(&format!(" {key} keys   ")), "{name}: {bar}");
    }
}

fn event(key: &str) -> KeyEvent {
    let code = match key {
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        "esc" => KeyCode::Esc,
        "enter" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "shift+tab" => KeyCode::BackTab,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "F1" => F1,
        "F12" => KeyCode::F(12),
        other => match other.strip_prefix("ctrl+") {
            Some(c) => {
                let code = KeyCode::Char(c.chars().next().unwrap());
                return KeyEvent::new(code, KeyModifiers::CONTROL);
            }
            None => {
                let mut chars = other.chars();
                let c = chars.next().unwrap();
                assert_eq!(chars.next(), None, "unknown key {other:?}");
                KeyCode::Char(c)
            }
        },
    };
    KeyEvent::from(code)
}

/// Everything a key can change: a selection is only a color.
fn state(app: &mut App) -> (Buffer, usize, bool) {
    let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
    terminal.draw(|f| super::render(app, f)).unwrap();
    let shown = terminal.backend().buffer().clone();
    (shown, app.screens.len(), app.quit)
}

// Some of the keys start a run or fetch data.
#[tokio::test]
async fn every_listed_key_does_something() {
    for (name, make) in SCREENS {
        let mut first = make();
        draw(&mut first);
        let mut all: Vec<Key> = keys::of_screen(&first);
        assert!(all.len() > 3, "{name}");
        all.extend(keys::everywhere(&first));
        for key in all.iter().flat_map(|key| key.keys.split_whitespace()) {
            // Some need that another one was pressed before, such as going up.
            let does_something = ["", "j", "s", "↓", "→", "g"].iter().any(|before| {
                let mut app = make();
                draw(&mut app);
                if !before.is_empty() {
                    app.on_key(event(before));
                }
                let before = state(&mut app);
                app.on_key(event(key));
                state(&mut app) != before
            });
            assert!(does_something, "{name}: {key}");
        }
    }
}

#[test]
fn form_says_what_is_missing_in_a_narrow_terminal_too() {
    let mut app = app();
    let procedure =
        json!({"name": "p", "steps": steps(), "params": [{"name": "a", "required": true}]});
    let procedure = serde_json::from_value(procedure).unwrap();
    let form = FormScreen::new(procedure, &Default::default(), &Redactor::default());
    app.screens.push(Screen::Form(form));
    press(&mut app, KeyCode::Enter);
    let shown = render(80, 24, |f| super::render(&mut app, f));
    assert!(
        shown.contains("✗ fill the required fields first (just type)"),
        "{shown}"
    );
}

#[test]
fn view_that_fetches_data_says_so_without_moving_its_bar() {
    let mut app = view();
    let before = draw(&mut app);
    let Some(Screen::View(screen)) = app.screens.last_mut() else {
        unreachable!()
    };
    let _ = screen.on_key(KeyEvent::from(KeyCode::Char('r')));
    let after = before.replace("   r refresh   ", "   ⟳ refresh   ");
    assert_ne!(after, before);
    assert_eq!(draw(&mut app), after);
}
