use consolier_core::{Redactor, Report, RunEvent, Verdict};
use consolier_spec::Procedure;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::text::Line;
use ratatui::widgets::{Block, List, ListItem, Paragraph};
use serde_json::Value;

use crate::app::Nav;
use crate::theme;

/// The visible window of a scrollback: `scroll` is the index one past the
/// last visible line (`None` = follow the tail). The window never shrinks:
/// scrolling up stops once the top is visible.
pub fn scroll_window(scroll: Option<usize>, len: usize, visible: usize) -> (usize, usize) {
    let floor = visible.min(len);
    let end = scroll.unwrap_or(len).clamp(floor, len);
    (end.saturating_sub(visible), end)
}

struct StepRow {
    id: Option<String>,
    verdict: Option<Verdict>,
    message: Option<String>,
}

pub struct RunScreen {
    procedure: String,
    steps: Vec<StepRow>,
    current: Option<usize>,
    output: Vec<String>,
    scroll: Option<usize>,
    report: Option<Report>,
    cancelled: bool,
    params: Value,
}

impl RunScreen {
    pub fn new(procedure: &Procedure, params: Value, redact: &Redactor) -> Self {
        // The params bar is display-only: store a redacted copy so secret
        // params never flash on screen before the first step message.
        let mut params = params;
        redact.redact_value(&mut params);
        let steps = procedure
            .steps
            .iter()
            .map(|s| StepRow {
                id: s.id.clone(),
                verdict: None,
                message: None,
            })
            .collect();
        RunScreen {
            procedure: procedure.name.clone(),
            steps,
            current: None,
            output: Vec::new(),
            scroll: None,
            report: None,
            cancelled: false,
            params,
        }
    }

    pub fn on_run_event(&mut self, ev: RunEvent) {
        match ev {
            RunEvent::StepStarted { index, .. } => self.current = Some(index),
            RunEvent::Output { line } => self.output.push(line),
            RunEvent::StepFinished {
                index,
                verdict,
                message,
            } => {
                if let Some(row) = self.steps.get_mut(index) {
                    row.verdict = Some(verdict);
                    row.message = message;
                }
            }
            RunEvent::Finished { .. } => {}
        }
    }

    pub fn finished(&self) -> bool {
        self.report.is_some()
    }

    pub fn on_done(&mut self, report: Report) {
        self.report = Some(report);
        self.current = None;
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if self.report.is_none() && !self.cancelled {
                    // First esc cancels; App sees Back and cancels the token.
                    self.cancelled = true;
                }
                Nav::Back
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let cur = self.scroll.unwrap_or(self.output.len());
                self.scroll = Some(cur.saturating_sub(1));
                Nav::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let cur = self.scroll.unwrap_or(self.output.len());
                let next = cur + 1;
                self.scroll = if next >= self.output.len() {
                    None
                } else {
                    Some(next)
                };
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
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(32), Constraint::Fill(1)]).areas(main);

        let items: Vec<ListItem> = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = s.id.clone().unwrap_or_else(|| format!("step #{}", i + 1));
                let line = match s.verdict {
                    Some(v) => Line::from(vec![
                        ratatui::text::Span::styled(format!("{v:5} "), theme::verdict_style(v)),
                        ratatui::text::Span::raw(name),
                    ]),
                    None if self.current == Some(i) => Line::styled(
                        format!("  ⟳   {name}"),
                        ratatui::style::Style::default().fg(theme::accent()),
                    ),
                    None => Line::styled(
                        format!("      {name}"),
                        ratatui::style::Style::default().fg(theme::muted()),
                    ),
                };
                ListItem::new(line)
            })
            .collect();

        let title = match &self.report {
            Some(r) => format!(
                " {} — {} ({:.2}s) ",
                self.procedure,
                r.verdict,
                r.duration.as_secs_f64()
            ),
            None => format!(" {} — running… ", self.procedure),
        };
        frame.render_widget(List::new(items).block(Block::bordered().title(title)), left);

        let visible = right.height.saturating_sub(2) as usize;
        let (start, end) = scroll_window(self.scroll, self.output.len(), visible);
        // Keep the stored position inside the same bounds so repeated key
        // presses beyond the top do not accumulate.
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        let text = self.output[start..end].join("\n");
        let at_tail = self.scroll.is_none_or(|s| s >= self.output.len());
        let following = if at_tail { "" } else { " (scrolled)" };
        frame.render_widget(
            Paragraph::new(text).block(
                Block::bordered()
                    .title(format!(" output ({} lines){following} ", self.output.len())),
            ),
            right,
        );

        let msg = self
            .steps
            .iter()
            .rev()
            .find_map(|s| s.message.clone())
            .unwrap_or_else(|| format!("params: {}", self.params));
        super::hint_bar(
            frame,
            bar,
            &format!(
                " esc {}   jk scroll   G follow   {msg}",
                if self.report.is_none() {
                    "cancel"
                } else {
                    "back"
                }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::scroll_window;

    #[test]
    fn window_never_shrinks_when_scrolling_past_the_top() {
        // 100 lines, 10 visible: fully scrolled up shows exactly [0, 10).
        assert_eq!(scroll_window(Some(0), 100, 10), (0, 10));
        assert_eq!(scroll_window(Some(5), 100, 10), (0, 10));
        assert_eq!(scroll_window(Some(10), 100, 10), (0, 10));
        assert_eq!(scroll_window(Some(11), 100, 10), (1, 11));
    }

    #[test]
    fn follow_and_short_output() {
        assert_eq!(scroll_window(None, 100, 10), (90, 100));
        // Fewer lines than the pane: always everything.
        assert_eq!(scroll_window(None, 3, 10), (0, 3));
        assert_eq!(scroll_window(Some(0), 3, 10), (0, 3));
        assert_eq!(scroll_window(Some(999), 3, 10), (0, 3));
        assert_eq!(scroll_window(None, 0, 10), (0, 0));
    }
}
