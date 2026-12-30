//! The keys of a screen: for the bar at its bottom, and for the window that
//! explains all of them and the signs of the screen.

use consolier_core::Verdict;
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

/// The signs that the current screen can show, in their colors. They are not
/// looked up on the screen, as a command can print the same ones.
fn signs(app: &App) -> Vec<(Span<'static>, &'static str)> {
    const DESTRUCTIVE: &str = "A procedure that can destroy something, so it asks first";
    let sign = |sign, meaning| (Span::raw(sign), meaning);
    let accent = Style::default().fg(theme::accent());
    let secret = sign("•••", "A secret, which is never shown");
    let cut = sign("…", "There is more than fits here, or it is not finished");
    let fold = [
        sign("▾", "An open branch of a tree"),
        sign("▸", "A folded branch of a tree"),
    ];
    let running = (Span::styled("⟳", accent), "Running now");
    let mut results = vec![Verdict::Ok, Verdict::Warn, Verdict::Fail, Verdict::Error];
    let mut signs = match app.screens.last() {
        Some(Screen::Home(_)) => {
            return vec![
                sign("◨", "A view, which shows live data"),
                sign("▸", "A procedure"),
                sign("⚠", DESTRUCTIVE),
            ];
        }
        Some(Screen::Form(_)) => {
            return vec![
                sign("⚠", DESTRUCTIVE),
                sign("▌", "Where the text you type goes"),
                sign("✗", "What keeps the procedure from running"),
                secret,
                cut,
            ];
        }
        Some(Screen::View(_)) => {
            let failed = Span::styled("⚠", theme::token_style("warn"));
            let mut signs = vec![
                sign("⟳", "Fetching the data again"),
                sign("↕", "The column that sorts the rows, and the direction"),
                (failed, "This data could not be fetched"),
            ];
            if app.is_typing() {
                signs.push(sign("▌", "Where the text you type goes"));
            }
            let [open, _] = fold;
            signs.extend([open, secret, cut]);
            signs
        }
        Some(Screen::Run(..)) => {
            results.push(Verdict::Skip);
            let [open, folded] = fold;
            vec![running, open, folded, secret, cut]
        }
        Some(Screen::SectionRun(..)) => {
            results.push(Verdict::Skip);
            vec![running, secret, cut]
        }
        Some(Screen::Spec(_) | Screen::Help(_)) | None => return Vec::new(),
    };
    signs.extend(results.into_iter().map(|result| {
        let word = Span::styled(result.to_string(), theme::verdict_style(result));
        (word, meaning(result))
    }));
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

/// The window, if it is open.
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
    let signs = signs(app).into_iter();
    let signs: Vec<_> = signs.map(|(sign, does)| (sign, does.to_string())).collect();
    let sections = [
        ("On this screen", explain(of_screen(app))),
        ("Everywhere", explain(everywhere(app))),
        ("Signs", signs),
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
