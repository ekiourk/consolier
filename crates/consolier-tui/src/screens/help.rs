//! `?`: the documentation, inside the binary. The same Markdown files that
//! build the web book are embedded at compile time, so the help always
//! matches the running version.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};

use super::markdown::Markdown;
use crate::app::Nav;
use crate::links::Links;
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
    pages: Vec<Markdown>,
    scroll: Option<usize>,
    pub links: Links,
}

impl HelpScreen {
    pub fn new() -> Self {
        let mut page = ListState::default();
        page.select(Some(0));
        HelpScreen {
            page,
            pages: PAGES.iter().map(|(_, text)| Markdown::new(text)).collect(),
            scroll: Some(0),
            links: Links::default(),
        }
    }

    fn page_index(&self) -> usize {
        self.page.selected().unwrap_or(0).min(PAGES.len() - 1)
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        let lines = self.pages[self.page_index()].len();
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

        let idx = self.page_index();
        let width = right.width.saturating_sub(2) as usize;
        let all = self.pages[idx].lines(width);
        let visible = right.height.saturating_sub(2) as usize;
        let (start, end) = super::run::scroll_window(self.scroll, all.len(), visible);
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        frame.render_widget(
            Paragraph::new(all[start..end].to_vec())
                .block(Block::bordered().title(format!(" {} ", PAGES[idx].0))),
            right,
        );
        self.links = Links::default();
        let inner = Block::bordered().inner(right);
        self.pages[idx].find_links(start..end, frame.buffer_mut(), inner, &mut self.links);
        super::hint_bar(
            frame,
            bar,
            " ←→/tab page   jk scroll   g/G top/bottom   esc close",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::markdown::{parse_page, wrap_item};

    #[test]
    fn everything_but_code_fits_an_80_column_terminal() {
        for (name, text) in PAGES {
            let items = parse_page(text);
            for item in items.iter().filter(|item| item.indent.is_some()) {
                for (line, _) in wrap_item(item, 58) {
                    assert!(line.width() <= 58, "{name}: {line}");
                }
            }
        }
    }
}
