//! The easter egg: ↑ ↑ ↓ ↓ ← → ← → b a anywhere opens the deck's own YAML —
//! the spec this very TUI was generated from. The tool's thesis, as a screen.

use consolier_spec::Deck;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};

use super::keys::{self, Key};
use crate::app::Nav;
use crate::data;
use crate::theme;

pub const KONAMI: [KeyCode; 10] = [
    KeyCode::Up,
    KeyCode::Up,
    KeyCode::Down,
    KeyCode::Down,
    KeyCode::Left,
    KeyCode::Right,
    KeyCode::Left,
    KeyCode::Right,
    KeyCode::Char('b'),
    KeyCode::Char('a'),
];

/// Feed every key press; true once the sequence completes.
#[derive(Default)]
pub struct KonamiDetector {
    progress: usize,
}

impl KonamiDetector {
    pub fn feed(&mut self, code: KeyCode) -> bool {
        if code == KONAMI[self.progress] {
            self.progress += 1;
        } else {
            // Allow immediate restart (e.g. Up after a broken run).
            self.progress = usize::from(code == KONAMI[0]);
        }
        if self.progress == KONAMI.len() {
            self.progress = 0;
            return true;
        }
        false
    }
}

pub struct SpecScreen {
    deck_name: String,
    lines: Vec<String>,
    scroll: Option<usize>,
}

impl SpecScreen {
    /// Read the deck's files back from disk, with a header per file.
    pub fn new(deck: &Deck) -> Self {
        let mut lines = vec![
            "This entire interface — every menu, view, form, and check —".to_string(),
            "was generated from the YAML below. Edit it, and the TUI follows.".to_string(),
            String::new(),
        ];
        let mut files = vec![deck.root.join("deck.yaml")];
        files.extend(deck.sections.iter().map(|s| s.file.clone()));
        for file in files {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| file.display().to_string());
            lines.push(format!("──── {name} ────"));
            match std::fs::read_to_string(&file) {
                Ok(text) => lines.extend(text.lines().map(String::from)),
                Err(e) => lines.push(format!("(unreadable: {e})")),
            }
            lines.push(String::new());
        }
        SpecScreen {
            deck_name: deck.meta.name.clone(),
            lines,
            scroll: Some(0),
        }
    }

    pub fn keys(&self) -> Vec<Key> {
        vec![
            Key::new("↑ ↓ j k", "jk scroll", "Scroll"),
            Key::new("pgup pgdn", "", "Scroll 20 lines"),
            Key::new("home g", "g/G top/bottom", "Go to the top"),
            Key::new("end G", "", "Go to the end"),
            Key::new("esc q", "esc back", "Go back"),
        ]
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Nav::Back,
            KeyCode::Up | KeyCode::Char('k') => {
                let cur = self.scroll.unwrap_or(self.lines.len());
                self.scroll = Some(cur.saturating_sub(1));
                Nav::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = self.scroll.unwrap_or(self.lines.len()) + 1;
                self.scroll = (next < self.lines.len()).then_some(next);
                Nav::None
            }
            KeyCode::PageUp => {
                let cur = self.scroll.unwrap_or(self.lines.len());
                self.scroll = Some(cur.saturating_sub(20));
                Nav::None
            }
            KeyCode::PageDown => {
                let next = self.scroll.unwrap_or(self.lines.len()) + 20;
                self.scroll = (next < self.lines.len()).then_some(next);
                Nav::None
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.scroll = Some(0);
                Nav::None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.scroll = None;
                Nav::None
            }
            _ => Nav::None,
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let visible = main.height.saturating_sub(2) as usize;
        let (start, end) = super::run::scroll_window(self.scroll, self.lines.len(), visible);
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        let body: Vec<Line> = self.lines[start..end]
            .iter()
            .map(|l| {
                let text = data::printable(l);
                if l.starts_with("────") {
                    Line::styled(text, theme::title_style())
                } else {
                    Line::raw(text)
                }
            })
            .collect();
        frame.render_widget(
            Paragraph::new(body).block(Block::bordered().title(format!(
                " 🥚 {} — the spec behind this TUI ({} lines) ",
                self.deck_name,
                self.lines.len()
            ))),
            main,
        );
        super::hint_bar(
            frame,
            bar,
            &format!("{}   (you found it)", keys::bar("?", &self.keys())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn konami_completes_and_resets() {
        let mut d = KonamiDetector::default();
        for code in KONAMI.iter().take(9) {
            assert!(!d.feed(*code));
        }
        assert!(d.feed(KeyCode::Char('a')));
        // Detector is reusable after firing.
        for code in KONAMI.iter().take(9) {
            assert!(!d.feed(*code));
        }
        assert!(d.feed(KeyCode::Char('a')));
    }

    #[test]
    fn wrong_key_resets_but_up_restarts() {
        let mut d = KonamiDetector::default();
        assert!(!d.feed(KeyCode::Up));
        assert!(!d.feed(KeyCode::Char('x'))); // broken run
        for code in KONAMI.iter().take(9) {
            assert!(!d.feed(*code));
        }
        assert!(d.feed(KeyCode::Char('a')));

        // A mismatch that is itself Up counts as a fresh start: after
        // Up,Up,Up the detector sits at progress 1, so Up,Down,Down,... works.
        let mut d = KonamiDetector::default();
        assert!(!d.feed(KeyCode::Up));
        assert!(!d.feed(KeyCode::Up));
        assert!(!d.feed(KeyCode::Up)); // mismatch, restarts at progress 1
        for code in KONAMI.iter().skip(1).take(8) {
            assert!(!d.feed(*code));
        }
        assert!(d.feed(KeyCode::Char('a')));
    }
}
