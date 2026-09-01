//! F1: the documentation, inside the binary. The same Markdown files that
//! build the web book are embedded at compile time, so the help always
//! matches the running version.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};

use crate::app::Nav;
use crate::theme;

const PAGES: &[(&str, &str)] = &[
    (
        "Using the TUI",
        include_str!("../../../../docs/USING_THE_TUI.md"),
    ),
    ("Quickstart", include_str!("../../../../docs/QUICKSTART.md")),
    ("Philosophy", include_str!("../../../../docs/PHILOSOPHY.md")),
    ("The deck spec", include_str!("../../../../docs/SPEC.md")),
    ("Plugins", include_str!("../../../../docs/PLUGINS.md")),
];

pub struct HelpScreen {
    page: ListState,
    scroll: Option<usize>,
}

impl HelpScreen {
    pub fn new() -> Self {
        let mut page = ListState::default();
        page.select(Some(0));
        HelpScreen {
            page,
            scroll: Some(0),
        }
    }

    fn current(&self) -> (&'static str, &'static str) {
        PAGES[self.page.selected().unwrap_or(0).min(PAGES.len() - 1)]
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        let lines = self.current().1.lines().count();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(1) => {
                return Nav::Back;
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => {
                let i = self.page.selected().unwrap_or(0);
                self.page.select(Some(i.saturating_sub(1)));
                self.scroll = Some(0);
            }
            KeyCode::Right | KeyCode::Char('L') | KeyCode::Tab => {
                let i = self.page.selected().unwrap_or(0);
                self.page.select(Some((i + 1).min(PAGES.len() - 1)));
                self.scroll = Some(0);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let cur = self.scroll.unwrap_or(lines);
                self.scroll = Some(cur.saturating_sub(1));
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = self.scroll.unwrap_or(lines) + 1;
                self.scroll = (next < lines).then_some(next);
            }
            KeyCode::PageUp => {
                let cur = self.scroll.unwrap_or(lines);
                self.scroll = Some(cur.saturating_sub(20));
            }
            KeyCode::PageDown => {
                let next = self.scroll.unwrap_or(lines) + 20;
                self.scroll = (next < lines).then_some(next);
            }
            KeyCode::Home | KeyCode::Char('g') => self.scroll = Some(0),
            KeyCode::End | KeyCode::Char('G') => self.scroll = None,
            _ => {}
        }
        Nav::None
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Length(20), Constraint::Fill(1)]).areas(main);

        let items: Vec<ListItem> = PAGES.iter().map(|(name, _)| ListItem::new(*name)).collect();
        frame.render_stateful_widget(
            List::new(items)
                .block(Block::bordered().title(" help "))
                .highlight_style(theme::selected_style()),
            left,
            &mut self.page,
        );

        let (name, text) = self.current();
        let all: Vec<&str> = text.lines().collect();
        let visible = right.height.saturating_sub(2) as usize;
        let (start, end) = super::run::scroll_window(self.scroll, all.len(), visible);
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        let mut in_code = false;
        let body: Vec<Line> = all[start..end]
            .iter()
            .map(|raw| markdown_line(raw, &mut in_code))
            .collect();
        frame.render_widget(
            Paragraph::new(body).block(Block::bordered().title(format!(" {name} "))),
            right,
        );
        super::hint_bar(
            frame,
            bar,
            " ←→/tab page   jk scroll   g/G top/bottom   esc close",
        );
    }
}

/// Just enough Markdown to be pleasant: headings, bullets, code fences.
fn markdown_line(raw: &str, in_code: &mut bool) -> Line<'static> {
    if raw.trim_start().starts_with("```") {
        *in_code = !*in_code;
        return Line::styled("", theme::token_style("muted"));
    }
    if *in_code {
        return Line::styled(format!("  {raw}"), theme::token_style("accent"));
    }
    if let Some(h) = raw.strip_prefix("# ") {
        return Line::styled(
            h.to_string(),
            theme::title_style().add_modifier(Modifier::UNDERLINED),
        );
    }
    if let Some(h) = raw.strip_prefix("## ") {
        return Line::styled(h.to_string(), theme::title_style());
    }
    if let Some(item) = raw.strip_prefix("- ") {
        return Line::from(vec![
            Span::styled("  • ".to_string(), Style::default().fg(theme::accent())),
            Span::raw(item.to_string()),
        ]);
    }
    Line::raw(raw.to_string())
}
