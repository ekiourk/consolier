use consolier_spec::Deck;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::text::Line;
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph, Wrap};

use super::keys::{self, Key};
use crate::app::Nav;
use crate::data;
use crate::theme;

#[derive(Clone)]
enum Entry {
    Section {
        name: String,
        /// How many `headless_only` procedures are left out of the menu.
        hidden: usize,
    },
    View {
        name: String,
        doc: Option<String>,
        section: String,
    },
    Procedure {
        name: String,
        doc: Option<String>,
        destructive: bool,
        section: String,
    },
}

impl Entry {
    fn section(&self) -> &str {
        match self {
            Entry::Section { name, .. } => name,
            Entry::View { section, .. } | Entry::Procedure { section, .. } => section,
        }
    }
}

pub struct HomeScreen {
    deck_name: String,
    entries: Vec<Entry>,
    state: ListState,
}

impl HomeScreen {
    pub fn new(deck: &Deck) -> Self {
        let mut entries = Vec::new();
        for ls in &deck.sections {
            let s = &ls.section;
            entries.push(Entry::Section {
                name: s.section.clone(),
                hidden: s.procedures.iter().filter(|p| p.headless_only).count(),
            });
            for v in &s.views {
                entries.push(Entry::View {
                    name: v.name.clone(),
                    doc: v.doc.clone(),
                    section: s.section.clone(),
                });
            }
            for p in s.procedures.iter().filter(|p| !p.headless_only) {
                entries.push(Entry::Procedure {
                    name: p.name.clone(),
                    doc: p.doc.clone(),
                    destructive: p.destructive,
                    section: s.section.clone(),
                });
            }
        }
        let mut state = ListState::default();
        // Without views or procedures in the menu, a heading is all there is.
        let first = entries
            .iter()
            .position(|e| !matches!(e, Entry::Section { .. }));
        state.select(first.or((!entries.is_empty()).then_some(0)));
        HomeScreen {
            deck_name: deck.meta.name.clone(),
            entries,
            state,
        }
    }

    fn selected(&self) -> Option<&Entry> {
        self.state.selected().and_then(|i| self.entries.get(i))
    }

    fn move_selection(&mut self, delta: i64) {
        let len = self.entries.len() as i64;
        if len == 0 {
            return;
        }
        let i = (self.state.selected().unwrap_or(0) as i64 + delta).rem_euclid(len);
        self.state.select(Some(i as usize));
    }

    pub fn keys(&self) -> Vec<Key> {
        vec![
            Key::new("↑ ↓ j k", "↑↓/jk move", "Select another entry"),
            Key::new(
                "enter",
                "enter open",
                "Open the view, or the form of the procedure",
            ),
            Key::new(
                "a",
                "a run-all section",
                "Run every procedure of this section, except those that ask first",
            ),
            Key::new("/ p", "/ palette", "Jump to any view or procedure"),
            Key::new("esc q", "q quit", "Quit"),
        ]
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => Nav::Quit,
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_selection(1);
                Nav::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(-1);
                Nav::None
            }
            KeyCode::Enter => match self.selected() {
                Some(Entry::View { name, .. }) => Nav::OpenView(name.clone()),
                Some(Entry::Procedure { name, .. }) => Nav::OpenForm {
                    procedure: name.clone(),
                    prefill: Default::default(),
                    confirm: false,
                },
                _ => Nav::None,
            },
            KeyCode::Char('a') => match self.selected() {
                Some(e) => Nav::RunSection(e.section().to_string()),
                None => Nav::None,
            },
            KeyCode::Char('/') | KeyCode::Char('p') => Nav::OpenPalette,
            _ => Nav::None,
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(45), Constraint::Fill(1)]).areas(main);

        let items: Vec<ListItem> = self
            .entries
            .iter()
            .map(|e| match e {
                Entry::Section { name, .. } => {
                    ListItem::new(Line::styled(name.clone(), theme::title_style()))
                }
                Entry::View { name, .. } => ListItem::new(format!("  ◨ {name}")),
                Entry::Procedure {
                    name, destructive, ..
                } => {
                    let glyph = if *destructive { "⚠" } else { "▸" };
                    ListItem::new(format!("  {glyph} {name}"))
                }
            })
            .collect();
        let list = List::new(items)
            .block(Block::bordered().title(format!(" {} ", self.deck_name)))
            .highlight_style(theme::selected_style());
        frame.render_stateful_widget(list, left, &mut self.state);

        let doc = match self.selected() {
            Some(Entry::View { name, doc, .. }) => {
                format!("view: {name}\n\n{}", doc.as_deref().unwrap_or(""))
            }
            Some(Entry::Procedure {
                name,
                doc,
                destructive,
                ..
            }) => format!(
                "procedure: {name}{}\n\n{}",
                if *destructive { "  (destructive)" } else { "" },
                doc.as_deref().unwrap_or("")
            ),
            Some(Entry::Section { name, hidden }) if *hidden > 0 => {
                let (count, them) = match hidden {
                    1 => ("1 procedure is".to_string(), "it"),
                    n => (format!("{n} procedures are"), "them"),
                };
                format!(
                    "section: {name}\n\n{count} not in this menu (headless_only). \
                     / finds {them}, and a runs {them} with the section."
                )
            }
            _ => String::new(),
        };
        frame.render_widget(
            Paragraph::new(data::printable(&doc))
                .wrap(Wrap { trim: false })
                .block(Block::bordered()),
            right,
        );
        let hints = format!("{}   F12 logs", keys::bar("?", &self.keys()));
        super::hint_bar(frame, bar, &hints);
    }
}
