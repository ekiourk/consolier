//! The keys of a screen: for the bar at its bottom, and for the window that
//! explains all of them.

use ratatui::Frame;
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

/// The window, if it is open.
pub fn render(app: &mut App, frame: &mut Frame) {
    let Some(scroll) = app.keys_window else {
        return;
    };
    let screen = of_screen(app);
    let everywhere = everywhere(app);
    let room = usize::from(frame.area().width.min(WIDTH).saturating_sub(4));
    let widths = screen
        .iter()
        .chain(&everywhere)
        .map(|k| data::width(&k.keys));
    let column = widths.max().unwrap_or(0);

    let mut lines = Vec::new();
    for (title, keys) in [("On this screen", screen), ("Everywhere", everywhere)] {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(title, theme::title_style()));
        for key in keys {
            let pad = " ".repeat(column - data::width(&key.keys) + 2);
            let mut start = format!("{}{pad}", key.keys);
            let does = data::printable(&key.does).into_owned();
            for part in data::wrap(&does, room.saturating_sub(column + 2).max(1)) {
                let blank = " ".repeat(column + 2);
                let start = std::mem::replace(&mut start, blank);
                let start = Span::styled(start, Style::default().fg(theme::accent()));
                lines.push(Line::from(vec![start, Span::raw(part)]));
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
