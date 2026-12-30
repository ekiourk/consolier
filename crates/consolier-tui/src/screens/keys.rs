//! The keys of a screen: for the bar at its bottom, and for the window that
//! explains all of them and the signs on the screen.

use consolier_core::Verdict;
use ratatui::Frame;
use ratatui::buffer::{Buffer, Cell};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{App, Screen};
use crate::data;
use crate::theme;

const WIDTH: u16 = 76;

/// A key, or several that belong together.
pub struct Key {
    /// Separated by spaces, such as `↑ ↓ j k`. Empty for typing.
    pub keys: String,
    /// For the bar, such as `jk move`. Empty if it is only in the window.
    pub short: String,
    /// What it does, in a few words.
    pub does: String,
}

impl Key {
    pub fn new(keys: &str, short: &str, does: &str) -> Key {
        Key {
            keys: keys.into(),
            short: short.into(),
            does: does.into(),
        }
    }
}

/// The text of the bar. `help` is the key that opens the window.
pub fn bar(help: &str, keys: &[Key]) -> String {
    let mut bar = format!(" {help} keys");
    for key in keys.iter().filter(|key| !key.short.is_empty()) {
        bar.push_str("   ");
        bar.push_str(&key.short);
    }
    bar
}

/// The keys that work on the current screen.
pub fn of_screen(app: &App) -> Vec<Key> {
    let doc = |procedure: &str| app.find_procedure(procedure)?.doc.clone();
    match app.screens.last() {
        Some(Screen::Home(s)) => s.keys(),
        Some(Screen::View(s)) => s.keys(doc),
        Some(Screen::Form(s)) => s.keys(),
        Some(Screen::Run(s, _)) => s.keys(),
        Some(Screen::SectionRun(s, _)) => s.keys(),
        Some(Screen::Spec(s)) => s.keys(),
        // The manual has its own bar, and there the key leads back.
        Some(Screen::Help(_)) | None => Vec::new(),
    }
}

/// The keys that work on every screen.
pub fn everywhere(app: &App) -> Vec<Key> {
    let help = if app.is_typing() { "F1" } else { "? F1" };
    vec![
        Key::new("ctrl+p", "", "Jump to any view or procedure"),
        Key::new("F12", "", "Show or hide the logs"),
        Key::new(help, "", "Show this window; again for the manual"),
        Key::new("ctrl+c", "", "Quit"),
    ]
}

/// The signs that mean something on the current screen.
fn signs(app: &App) -> Vec<(&'static str, &'static str)> {
    let on_home = matches!(app.screens.last(), Some(Screen::Home(_)));
    let on_view = matches!(app.screens.last(), Some(Screen::View(_)));
    let mut signs = vec![
        ("◨", "A view, which shows live data"),
        match on_home {
            true => ("▸", "A procedure"),
            false => ("▸", "A folded branch"),
        },
        ("▾", "An open branch"),
        match on_view {
            true => ("⚠", "This data could not be fetched"),
            false => (
                "⚠",
                "A procedure that can destroy something, so it asks first",
            ),
        },
        match on_view {
            true => ("⟳", "Fetching the data again"),
            false => ("⟳", "Running now"),
        },
        ("↕", "The column that sorts the rows, and the direction"),
        ("✗", "What keeps the procedure from running"),
        ("•••", "A secret, which is never shown"),
        ("…", "There is more than fits here, or it is not finished"),
    ];
    // Elsewhere this is a piece of a gauge.
    if app.is_typing() {
        signs.push(("▌", "Where the text you type goes"));
    }
    signs
}

fn meaning(result: Verdict) -> &'static str {
    match result {
        Verdict::Ok => "As expected",
        Verdict::Warn => "Not as expected, but the deck says it is only a warning",
        Verdict::Fail => "Checked, and not as expected",
        Verdict::Error => "It could not run or be checked, or it was cancelled",
        Verdict::Skip => "Did not run",
    }
}

/// The signs and results that are on the screen now, in the color they have
/// there.
fn legend(app: &App, screen: &Buffer) -> Vec<(Span<'static>, &'static str)> {
    let signs = signs(app).into_iter().filter_map(|(sign, meaning)| {
        let cell = find(screen, sign, |_| true)?;
        Some((Span::styled(sign, Style::default().fg(cell.fg)), meaning))
    });
    let results = [
        Verdict::Ok,
        Verdict::Warn,
        Verdict::Fail,
        Verdict::Error,
        Verdict::Skip,
    ];
    let results = results.into_iter().filter_map(|result| {
        // The same word in some text has another style.
        let style = theme::verdict_style(result);
        let is_result =
            |cell: &Cell| Some(cell.fg) == style.fg && cell.modifier.contains(style.add_modifier);
        let word = result.to_string();
        find(screen, &word, is_result)?;
        Some((Span::styled(word, style), meaning(result)))
    });
    signs.chain(results).collect()
}

/// The first cell of the first place with this text, all in cells that match.
fn find<'a>(screen: &'a Buffer, text: &str, matches: impl Fn(&Cell) -> bool) -> Option<&'a Cell> {
    let width = usize::from(screen.area.width).max(1);
    let length = text.chars().count();
    let places = screen
        .content
        .chunks(width)
        .flat_map(|row| row.windows(length));
    let mut places = places.filter(|cells| {
        let mut wanted = cells.iter().zip(text.chars());
        wanted.all(|(cell, c)| cell.symbol().chars().eq([c]) && matches(cell))
    });
    places.next()?.first()
}

/// The window, if it is open. Everything else has to be drawn before it.
pub fn render(app: &mut App, frame: &mut Frame) {
    let Some(scroll) = app.keys_window else {
        return;
    };
    let accent = Style::default().fg(theme::accent());
    let explain = |keys: Vec<Key>| -> Vec<(Span<'static>, String)> {
        let rows = keys.into_iter();
        rows.map(|key| (Span::styled(key.keys, accent), key.does))
            .collect()
    };
    let signs = legend(app, frame.buffer_mut()).into_iter();
    let signs: Vec<_> = signs.map(|(sign, does)| (sign, does.to_string())).collect();
    let sections = [
        ("On this screen", explain(of_screen(app))),
        ("Everywhere", explain(everywhere(app))),
        ("Signs on this screen", signs),
    ];
    let room = usize::from(frame.area().width.min(WIDTH).saturating_sub(4));
    let rows = sections.iter().flat_map(|(_, rows)| rows);
    let column = rows.map(|(start, _)| start.width()).max().unwrap_or(0) + 2;

    let mut lines = Vec::new();
    for (title, rows) in sections.into_iter().filter(|(_, rows)| !rows.is_empty()) {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(title, theme::title_style()));
        for (start, does) in rows {
            let mut pad = column - start.width();
            let mut start = Some(start);
            let does = data::printable(&does).into_owned();
            for part in data::wrap(&does, room.saturating_sub(column).max(1)) {
                let mut line = Line::default();
                line.spans.extend(start.take());
                line.spans.push(Span::raw(" ".repeat(pad)));
                line.spans.push(Span::raw(part.trim_start().to_string()));
                lines.push(line);
                pad = column;
            }
        }
    }

    let height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let area = super::centered(frame.area(), WIDTH, height.saturating_add(2));
    let hidden = height.saturating_sub(area.height.saturating_sub(2));
    let scroll = scroll.min(hidden);
    app.keys_window = Some(scroll);
    let block = Block::bordered()
        .title(" keys ")
        .title_bottom(match hidden {
            0 => " ? manual   esc close ",
            _ => " ? manual   esc close   jk scroll ",
        })
        .padding(ratatui::widgets::Padding::horizontal(1))
        .border_style(Style::default().fg(theme::accent()));
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)).block(block), area);
}
