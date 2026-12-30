//! Procedures marked `headless_only`: out of the menu, still reachable.

use consolier_core::{Redactor, Registry};
use consolier_spec::{Deck, LoadedSection};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use serde_json::json;

use super::home::HomeScreen;
use super::snapshot_tests::render;
use crate::app::{App, Palette, Screen};

/// Section `Probes` has only a headless procedure, `Host` one of each kind.
fn deck() -> Deck {
    let steps = json!([{"exec": {"cmd": ["true"]}}]);
    let probe = |name| json!({"name": name, "headless_only": true, "steps": steps});
    let sections = [
        json!({"section": "Probes", "procedures": [probe("probe-api")]}),
        json!({"section": "Host", "procedures": [
            probe("probe-disk"),
            {"name": "clean-up", "steps": steps},
        ]}),
    ];
    let load = |section| LoadedSection {
        file: "s.yaml".into(),
        section: serde_json::from_value(section).unwrap(),
    };
    Deck {
        root: "/dev/null".into(),
        meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
        sections: sections.into_iter().map(load).collect(),
    }
}

pub(super) fn app() -> App {
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let redact = Redactor::default();
    App::new(
        deck(),
        json!({}),
        Registry::default(),
        redact,
        Default::default(),
        events,
    )
}

#[test]
fn menu_leaves_them_out() {
    let mut home = HomeScreen::new(&deck());
    let shown = render(80, 12, |f| home.render(f));
    assert!(
        shown.contains("clean-up") && !shown.contains("probe-"),
        "{shown}"
    );
}

#[test]
fn section_heading_says_how_many_are_hidden() {
    let mut home = HomeScreen::new(&deck());
    // The first procedure in the menu is selected; its heading is above it.
    let _ = home.on_key(KeyEvent::from(KeyCode::Up));
    let shown = render(80, 12, |f| home.render(f));
    assert!(shown.contains("1 procedure is not in this menu"), "{shown}");
}

#[test]
fn palette_lists_them_last_and_marked() {
    let mut app = app();
    app.palette = Some(Palette {
        input: String::new(),
        selected: 0,
    });
    let shown = render(80, 20, |f| super::render(&mut app, f));
    let row = |text| shown.lines().position(|line| line.contains(text));
    assert!(
        row("▸ clean-up  — Host").unwrap() < row("▸ probe-api").unwrap(),
        "{shown}"
    );
    assert!(
        shown.contains("probe-disk  — Host, headless only"),
        "{shown}"
    );
}

#[tokio::test]
async fn run_all_includes_them() {
    let mut app = app();
    app.request_run_section("Host".into());
    let Some(Screen::SectionRun(screen, _)) = app.screens.last_mut() else {
        panic!("the section run did not open");
    };
    let shown = render(80, 12, |f| screen.render(f));
    assert!(shown.contains("probe-disk"), "{shown}");
}

/// The palette of a deck with 15 ordinary procedures and one probe, after
/// pressing Down this many times, or other keys.
fn long_palette(downs: usize) -> String {
    long_palette_after(&vec![KeyCode::Down; downs])
}

fn long_palette_after(keys: &[KeyCode]) -> String {
    let steps = json!([{"exec": {"cmd": ["true"]}}]);
    let mut procedures = vec![json!({"name": "probe", "headless_only": true, "steps": steps})];
    procedures.extend((1..=15).map(|n| json!({"name": format!("job-{n:02}"), "steps": steps})));
    let mut app = app();
    let mut deck = deck();
    deck.sections.truncate(1);
    let section = json!({"section": "Host", "procedures": procedures});
    deck.sections[0].section = serde_json::from_value(section).unwrap();
    app.deck = std::sync::Arc::new(deck);
    app.palette = Some(Palette {
        input: String::new(),
        selected: 0,
    });
    for key in keys {
        app.on_key(KeyEvent::from(*key));
    }
    render(80, 20, |f| super::render(&mut app, f))
}

#[test]
fn palette_scrolls_to_the_selected_item() {
    let shown = long_palette(15);
    assert!(shown.contains("▸ probe  — Host"), "{shown}");
}

#[test]
fn palette_selection_stops_at_the_last_item() {
    // Up works at once, however often Down was pressed.
    let mut keys = vec![KeyCode::Down; 40];
    keys.push(KeyCode::Up);
    let shown = long_palette_after(&keys);
    assert!(shown.contains("15 of 16"), "{shown}");
}

#[test]
fn palette_says_how_many_items_there_are() {
    let shown = long_palette(0);
    assert!(shown.contains("1 of 16"), "{shown}");
}

#[test]
fn section_is_selected_when_the_menu_has_nothing_else() {
    let mut deck = deck();
    deck.sections.truncate(1);
    let mut home = HomeScreen::new(&deck);
    let shown = render(80, 12, |f| home.render(f));
    assert!(shown.contains("1 procedure is not in this menu"), "{shown}");
}
