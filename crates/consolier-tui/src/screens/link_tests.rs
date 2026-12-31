//! Addresses that are cut or wrapped on the screen open in full.

use consolier_core::Redactor;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use serde_json::{Value, json};

use super::form::FormScreen;
use super::help::HelpScreen;
use super::run_tests::{Run, ok};
use super::snapshot_tests::render;
use super::view::ViewScreen;
use crate::app::{App, Confirm, Screen};

/// A view with one widget for the source `data`, which has this value.
fn view(mut widget: Value, data: Value, secrets: &[&str]) -> App {
    if widget["content"].is_null() {
        widget["from"] = json!("data");
    }
    let view = json!({
        "name": "Links",
        "sources": {"data": {"exec": {"cmd": ["true"]}}},
        "layout": {"widget": widget},
    });
    let redact = Redactor::new(secrets.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let mut screen = ViewScreen::new(serde_json::from_value(view).unwrap(), &redact);
    screen.set_snapshot([("data".to_string(), data)].into_iter().collect());
    showing(Screen::View(Box::new(screen)))
}

fn showing(screen: Screen) -> App {
    let mut app = super::headless_only_tests::app();
    app.screens.push(screen);
    app
}

fn showing_run(run: Run) -> App {
    let mut app = super::headless_only_tests::app();
    let (active, _) = app.new_run();
    app.screens.push(Screen::Run(run.screen, active));
    app
}

fn draw(app: &mut App, width: u16, height: u16) -> String {
    render(width, height, |f| super::render(app, f))
}

/// Draws after every key, as the event loop does.
fn press(app: &mut App, keys: &str, width: u16, height: u16) {
    draw(app, width, height);
    for key in keys.chars() {
        app.on_key(KeyEvent::from(KeyCode::Char(key)));
        draw(app, width, height);
    }
}

/// The text of each link on the screen, and where it leads.
fn links(app: &mut App, width: u16, height: u16) -> Vec<(String, String)> {
    let shown = draw(app, width, height);
    let links = shown.split("\x1b]8;id=url;").skip(1).map(|link| {
        let (address, rest) = link.split_once("\x1b\\").unwrap();
        let text = rest.split_once("\x1b]8;;").unwrap().0;
        (text.to_string(), address.to_string())
    });
    links.collect()
}

fn pairs(wanted: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = wanted.iter();
    pairs.map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

const LONG: &str = "https://a.example/builds/2026/12/30/web/artifacts";

fn table() -> Value {
    json!({"type": "table", "columns": ["n", "url"], "filter": true})
}

/// Rows whose addresses look the same once they are cut.
fn builds(count: usize) -> Value {
    let rows = (1..=count).map(|n| json!({"n": n, "url": format!("{LONG}/{n}")}));
    rows.collect()
}

#[test]
fn cut_cells_of_a_table_open_their_own_address() {
    let mut app = view(table(), builds(2), &[]);
    let (one, two) = (format!("{LONG}/1"), format!("{LONG}/2"));
    // One column for the number and one between them leave 30, with the mark.
    let text = "https://a.example/builds/2026";
    let wanted = pairs(&[(text, &one), (text, &two)]);
    assert_eq!(links(&mut app, 34, 8), wanted);
}

#[test]
fn cut_cells_open_their_own_address_after_scrolling_sorting_and_filtering() {
    let opens = |keys: &str| {
        let mut app = view(table(), builds(30), &[]);
        press(&mut app, keys, 34, 7);
        let links = links(&mut app, 34, 7).into_iter();
        let numbers = links.map(|(_, address)| address.rsplit_once('/').unwrap().1.to_string());
        numbers.collect::<Vec<_>>()
    };
    assert_eq!(opens(&"j".repeat(20)), ["19", "20", "21"]);
    assert_eq!(opens("sS"), ["30", "29", "28"]);
    assert_eq!(opens("/ts/2"), ["2", "20", "21"]);
}

#[test]
fn wrapped_address_opens_in_full_from_every_line() {
    let text = json!(format!("see {LONG} now"));
    let wanted = pairs(&[
        ("https://a.example/builds/2026/", LONG),
        ("12/30/web/artifacts", LONG),
    ]);
    for widget in ["text", "markdown"] {
        let mut app = view(json!({"type": widget}), text.clone(), &[]);
        assert_eq!(links(&mut app, 32, 8), wanted, "{widget}");
    }
}

#[test]
fn wrapped_addresses_that_start_the_same_are_told_apart() {
    let text = json!(format!("{LONG}/1\n{LONG}/2"));
    let mut app = view(json!({"type": "text"}), text, &[]);
    let found = links(&mut app, 32, 8).into_iter().map(|(_, to)| to);
    let (one, two) = (format!("{LONG}/1"), format!("{LONG}/2"));
    assert_eq!(found.collect::<Vec<_>>(), [&one[..], &one, &two, &two]);
}

#[test]
fn address_cut_at_the_edge_of_a_panel_opens_in_full() {
    let line = json!(format!("open {LONG}"));
    let mut log = view(json!({"type": "log"}), line, &[]);
    let wanted = pairs(&[("https://a.example/builds/", LONG)]);
    assert_eq!(links(&mut log, 32, 5), wanted);

    let mut tree = view(json!({"type": "tree"}), json!({"at": LONG}), &[]);
    let wanted = pairs(&[("https://a.example/builds/", LONG)]);
    assert_eq!(links(&mut tree, 31, 5), wanted);
}

#[test]
fn keys_and_values_that_are_cut_open_in_full() {
    let data = json!({"https://k.example/one/two/three": LONG});
    let mut app = view(json!({"type": "keyvalue"}), data, &[]);
    let found = links(&mut app, 60, 5).into_iter().map(|(_, to)| to);
    let wanted = ["https://k.example/one/two/three", LONG];
    assert_eq!(found.collect::<Vec<_>>(), wanted);
}

#[test]
fn address_that_exactly_fills_its_panel_is_a_link() {
    let mut app = view(json!({"type": "log"}), json!(LONG), &[]);
    let width = LONG.len() as u16 + 2;
    assert_eq!(links(&mut app, width, 5), pairs(&[(LONG, LONG)]));
}

#[test]
fn wide_character_that_does_not_fit_is_not_forgotten() {
    // One column is left, and 東 needs two.
    let address = "https://a.example/東/x";
    let full = "https://a.example/%E6%9D%B1/x";
    let mut app = view(json!({"type": "log"}), json!(address), &[]);
    let wanted = pairs(&[("https://a.example/", full)]);
    assert_eq!(links(&mut app, 21, 5), wanted);
}

#[test]
fn address_with_a_masked_secret_out_of_sight_is_not_a_link() {
    let address = format!("{LONG}?token=hunter2hunter2");
    for widget in ["log", "text", "markdown"] {
        let mut app = view(json!({"type": widget}), json!(address), &["hunter2hunter2"]);
        assert_eq!(links(&mut app, 32, 3), [], "{widget}");
    }
    let mut app = view(
        table(),
        json!([{"n": 1, "url": address}]),
        &["hunter2hunter2"],
    );
    assert_eq!(links(&mut app, 34, 8), []);
}

fn markdown(text: &str) -> App {
    view(
        json!({"type": "markdown", "content": text}),
        json!(null),
        &[],
    )
}

#[test]
fn text_of_a_markdown_link_opens_its_address() {
    let mut app = markdown(
        "Read [the *run* book](https://a.example/book \"Book\") and [here](http://b.example).",
    );
    let wanted = pairs(&[
        ("the *run* book", "https://a.example/book"),
        ("here", "http://b.example"),
    ]);
    assert_eq!(links(&mut app, 60, 5), wanted);
}

#[test]
fn markdown_link_may_have_brackets_in_its_address() {
    let page = "https://en.wikipedia.org/wiki/Queue_(data_type)";
    let mut app = markdown(&format!("a [queue]({page}) (new)"));
    assert_eq!(links(&mut app, 60, 5), pairs(&[("queue", page)]));
    assert!(draw(&mut app, 60, 5).contains(" (new)"));
}

#[test]
fn wrapped_markdown_link_opens_from_every_line() {
    let mut app = markdown("- one two [three four five](https://a.example) six\n");
    let to = "https://a.example";
    assert_eq!(
        links(&mut app, 20, 6),
        pairs(&[("three", to), ("four five", to)])
    );
}

#[test]
fn markdown_link_in_a_table_is_on_its_own_text() {
    let text = "| name | page |\n|---|---|\n| **web** | [docs](https://a.example/web) |\n";
    let wanted = pairs(&[("docs", "https://a.example/web")]);
    assert_eq!(links(&mut markdown(text), 40, 6), wanted);
}

#[test]
fn markdown_link_to_anything_else_is_only_text() {
    for to in [
        "SPEC.md",
        "ftp://a.example",
        "file:///etc/passwd",
        "https://•••/x",
    ] {
        let mut app = markdown(&format!("the [page]({to}) here"));
        assert_eq!(links(&mut app, 40, 5), [], "{to}");
    }
}

#[test]
fn links_in_the_help_open() {
    let mut help = HelpScreen::new();
    let _ = help.on_key(KeyEvent::from(KeyCode::Right));
    let mut app = showing(Screen::Help(help));
    let runs = "https://github.com/ekiourk/consolier/actions/workflows/ci.yml";
    let found = links(&mut app, 100, 60);
    assert!(
        found.contains(&("the CI runs".into(), runs.into())),
        "{found:?}"
    );
}

#[test]
fn cut_and_wrapped_addresses_of_a_run_open_in_full() {
    let step = || json!([{"id": "a", "exec": {"cmd": ["true"]}}]);
    let output = json!([
        {"widget": "text", "from": "a | .text"},
        {"widget": "log", "from": "a | .text"},
        {"widget": "table", "from": "a | .rows"},
        {"widget": "keyvalue", "from": "a | .rows[0]"},
        {"widget": "tree", "from": "a | .rows"},
        {"widget": "markdown", "from": "a | .text"},
    ]);
    let result = json!({"text": LONG, "rows": [{"url": LONG}]});
    let run = Run::new(step(), output, &[], &[ok(result)]);
    let mut app = showing_run(run);
    let found = links(&mut app, 60, 50);
    // The text is on two lines, and so is the Markdown.
    let wanted = vec![LONG; 8];
    let found: Vec<&str> = found.iter().map(|(_, to)| &to[..]).collect();
    assert_eq!(found, wanted, "{}", draw(&mut app, 60, 50));
}

#[test]
fn cut_address_in_printed_output_opens_in_full() {
    let steps = json!([{"id": "a", "exec": {"cmd": ["true"]}}]);
    let printed = format!("see {LONG}");
    let json = format!(r#"{{"url":"{LONG}"}}"#);
    for line in [&printed, &json] {
        let run = Run::new(steps.clone(), json!([]), &[(0, line)], &[]);
        let mut app = showing_run(run);
        let found = links(&mut app, 60, 10);
        assert_eq!(found.len(), 1, "{line}");
        assert_eq!(found[0].1, LONG);
    }
}

#[test]
fn window_over_a_link_stays_complete() {
    let mut app = view(json!({"type": "log"}), json!(vec![LONG; 12]), &[]);
    app.confirm = Some(Confirm {
        message: "Sure?".into(),
        procedure: "x".into(),
        params: json!({}),
    });
    let shown = draw(&mut app, 44, 14);
    let window = shown.lines().find(|line| line.contains("Sure?")).unwrap();
    assert!(!window.contains("\x1b]8"), "{window:?}");
    assert!(!links(&mut app, 44, 14).is_empty());
}

/// Where the links on the screen lead.
fn addresses(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let links = links(app, width, height).into_iter();
    links.map(|(_, to)| to).collect()
}

#[test]
fn text_after_a_tab_or_a_color_code_is_not_part_of_an_address() {
    let steps = json!([{"id": "a", "exec": {"cmd": ["true"]}}]);
    for text in [
        "GET https://a.example/x\t200 OK",
        "GET https://a.example/x\u{1b}[0m done",
        "GET https://a.example/x\u{200b}y",
    ] {
        for widget in ["log", "text", "markdown", "keyvalue", "table"] {
            let mut widget = json!({"type": widget});
            if widget["type"] == "table" {
                widget["columns"] = json!(["at"]);
            }
            let data = match widget["type"].as_str() {
                Some("keyvalue" | "table") => json!({"at": text}),
                _ => json!(text),
            };
            let mut app = view(widget.clone(), data, &[]);
            let found = addresses(&mut app, 80, 6);
            assert_eq!(found, ["https://a.example/x"], "{widget} {text:?}");
        }
        for output in ["log", "text", "keyvalue"] {
            let from = match output {
                "keyvalue" => "a",
                _ => "a | .text",
            };
            let panels = json!([{"widget": output, "from": from}]);
            let result = ok(json!({"text": text}));
            let run = Run::new(steps.clone(), panels, &[], &[result]);
            let found = addresses(&mut showing_run(run), 160, 12);
            assert_eq!(found, ["https://a.example/x"], "{output} {text:?}");
        }
        let run = Run::new(steps.clone(), json!([]), &[(0, text)], &[]);
        let found = addresses(&mut showing_run(run), 120, 10);
        assert_eq!(found, ["https://a.example/x"], "printed {text:?}");
    }
}

#[test]
fn tab_in_a_cut_key_does_not_join_its_parts() {
    let data = json!({"https://a.example/\tone/two/three/four": 1});
    let mut app = view(json!({"type": "keyvalue"}), data, &[]);
    assert_eq!(addresses(&mut app, 60, 5), ["https://a.example/"]);
}

#[test]
fn address_with_an_unusual_character_is_not_cut_short_by_the_panel() {
    let line = "https://a.example/builds/{id}/artifacts";
    for width in 24..60 {
        let mut app = view(json!({"type": "log"}), json!(line), &[]);
        assert_eq!(links(&mut app, width, 5), [], "{width}");
    }
}

#[test]
fn cut_values_of_a_form_open_in_full() {
    let procedure = json!({
        "name": "deploy",
        "params": [
            {"name": "first", "default": "x"},
            {"name": "page", "default": LONG},
            {"name": "short", "default": "https://a.example/x"},
        ],
        "steps": [{"exec": {"cmd": ["true"]}}],
    });
    let procedure = serde_json::from_value(procedure).unwrap();
    let redact = Redactor::new(Vec::<String>::new());
    let form = FormScreen::new(procedure, &Default::default(), &redact, false);
    let mut app = showing(Screen::Form(form));
    for width in [60, 80, 160] {
        let wanted = [LONG, "https://a.example/x"];
        assert_eq!(addresses(&mut app, width, 14), wanted, "{width}");
    }
}

#[test]
fn markdown_link_after_an_unusual_character_is_on_its_own_text() {
    for before in ["⚠️", "👨‍👩‍👧", "🇬🇷", "東", "لا"] {
        let mut app = markdown(&format!("{before} see [docs](https://a.example/x) now"));
        let wanted = pairs(&[("docs", "https://a.example/x")]);
        assert_eq!(links(&mut app, 60, 5), wanted, "{before}");
    }
}

#[test]
fn link_far_outside_of_the_panel_does_not_appear_in_it() {
    let code = format!("```\n{} https://a.example/x\n```", "x".repeat(65_536));
    assert_eq!(links(&mut markdown(&code), 60, 5), []);
}

#[test]
fn wrapped_text_of_a_run_opens_the_addresses_of_the_visible_lines() {
    let steps = json!([{"id": "a", "exec": {"cmd": ["true"]}}]);
    let panels = json!([{"widget": "text", "from": "a | .text"}]);
    let lines: Vec<String> = (0..40).map(|n| format!("{LONG}/{n}")).collect();
    let result = ok(json!({"text": lines.join("\n")}));
    let run = Run::new(steps, panels, &[], &[result]);
    let mut app = showing_run(run);
    // Each address takes two lines, and four lines are visible.
    let shown = |app: &mut App| addresses(app, 80, 7);
    let to = |n: usize| format!("{LONG}/{n}");
    assert_eq!(shown(&mut app), [to(0), to(0), to(1), to(1)]);
    press(&mut app, "jj", 80, 7);
    assert_eq!(shown(&mut app), [to(1), to(1), to(2), to(2)]);
    press(&mut app, "G", 80, 7);
    assert_eq!(shown(&mut app), [to(38), to(38), to(39), to(39)]);
}

#[test]
fn cut_markdown_address_that_is_not_a_link_stays_none() {
    // One column is left at the end of the first line, and 東 needs two.
    for end in ["?t=•••", "Hodgkin–Huxley", "{id}"] {
        let text = json!(format!("https://a.example/東/{end}"));
        for widget in ["markdown", "text"] {
            let mut app = view(json!({"type": widget}), text.clone(), &[]);
            assert_eq!(links(&mut app, 21, 8), [], "{widget} {end}");
        }
    }
    let mut app = markdown("https://a.example/x\u{ad}y now");
    assert_eq!(links(&mut app, 60, 5), []);
}

#[test]
fn tab_in_the_help_of_a_form_does_not_join_its_words() {
    let procedure = json!({
        "name": "deploy",
        "doc": "see https://a.example/x\t200 ok",
        "params": [{"name": "first", "default": "x"}],
        "steps": [{"exec": {"cmd": ["true"]}}],
    });
    let procedure = serde_json::from_value(procedure).unwrap();
    let redact = Redactor::new(Vec::<String>::new());
    let form = FormScreen::new(procedure, &Default::default(), &redact, false);
    let mut app = showing(Screen::Form(form));
    assert_eq!(addresses(&mut app, 80, 14), ["https://a.example/x"]);
}
