use std::borrow::Cow;

use consolier_core::{RunEvent, SectionEvent, SectionReport, Verdict};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, Paragraph};

use super::keys::{self, Key};
use crate::app::Nav;
use crate::data;
use crate::theme;

pub struct SectionRunScreen {
    section: String,
    rows: Vec<(String, Option<Verdict>)>,
    current: Option<usize>,
    output: Vec<Output>,
    /// Lines of the output when it was last drawn.
    lines: usize,
    scroll: Option<usize>,
    report: Option<SectionReport>,
    exported: Option<String>,
}

enum Output {
    /// A line that a procedure printed.
    Printed(String),
    /// Why a procedure did not end OK.
    Reason(String),
}

impl Output {
    /// Its lines on the screen. A reason is wrapped, as it has to be readable.
    fn lines(&self, width: usize) -> Vec<Cow<'_, str>> {
        match self {
            Output::Printed(line) => vec![Cow::Borrowed(line)],
            Output::Reason(text) => {
                let text = data::printable(text);
                let lines = text.lines().flat_map(|line| {
                    let pieces = data::wrap(line, width).into_iter().enumerate();
                    pieces.map(|(i, piece)| match i {
                        0 => piece,
                        _ => piece.trim_start().to_string(),
                    })
                });
                lines.map(Cow::Owned).collect()
            }
        }
    }
}

impl SectionRunScreen {
    pub fn new(section: String, procedures: Vec<String>) -> Self {
        SectionRunScreen {
            section,
            rows: procedures.into_iter().map(|p| (p, None)).collect(),
            current: None,
            output: Vec::new(),
            lines: 0,
            scroll: None,
            report: None,
            exported: None,
        }
    }

    pub fn on_event(&mut self, ev: SectionEvent) {
        match ev {
            SectionEvent::ProcedureStarted { index, .. } => self.current = Some(index),
            SectionEvent::Run(RunEvent::Output { line, .. }) => {
                self.output.push(Output::Printed(line))
            }
            SectionEvent::Run(_) => {}
            SectionEvent::ProcedureFinished {
                index,
                verdict,
                reason,
            } => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.1 = Some(verdict);
                    // In the output, as there is little room next to the name.
                    if let Some(reason) = reason {
                        let text = format!("{}: {verdict} — {reason}", row.0);
                        self.output.push(Output::Reason(text));
                    }
                }
            }
        }
    }

    pub fn on_done(&mut self, report: SectionReport) {
        self.report = Some(report);
        self.current = None;
    }

    pub fn keys(&self) -> Vec<Key> {
        let mut keys = vec![
            match self.report {
                None => Key::new("esc q", "esc cancel", "Cancel the run and go back"),
                Some(_) => Key::new("esc q", "esc back", "Go back"),
            },
            Key::new("↑ ↓ j k", "jk scroll", "Scroll the output"),
            Key::new("end G", "", "Go to the end of the output and follow it"),
        ];
        if self.report.is_some() {
            keys.push(Key::new(
                "e",
                "e export markdown",
                "Write the report to a file",
            ));
        }
        keys
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Nav::Back,
            KeyCode::Up | KeyCode::Char('k') => {
                let cur = self.scroll.unwrap_or(self.lines);
                self.scroll = Some(cur.saturating_sub(1));
                Nav::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = self.scroll.unwrap_or(self.lines) + 1;
                self.scroll = (next < self.lines).then_some(next);
                Nav::None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.scroll = None;
                Nav::None
            }
            KeyCode::Char('e') => {
                if let Some(report) = &self.report {
                    self.exported = Some(export(report));
                }
                Nav::None
            }
            _ => Nav::None,
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(38), Constraint::Fill(1)]).areas(main);

        let items: Vec<ListItem> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, (name, verdict))| {
                let line = match verdict {
                    Some(v) => Line::from(vec![
                        Span::styled(format!("{v:5} "), theme::verdict_style(*v)),
                        Span::raw(name.clone()),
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
                " run-all {} — {} ({:.2}s) ",
                self.section,
                r.verdict,
                r.duration.as_secs_f64()
            ),
            None => format!(" run-all {} — running… ", self.section),
        };
        frame.render_widget(List::new(items).block(Block::bordered().title(title)), left);

        let width = usize::from(right.width.saturating_sub(2)).max(1);
        let output: Vec<Cow<str>> = self.output.iter().flat_map(|o| o.lines(width)).collect();
        self.lines = output.len();
        let visible = right.height.saturating_sub(2) as usize;
        let (start, end) = super::run::scroll_window(self.scroll, output.len(), visible);
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        let lines = output[start..end].join("\n");
        frame.render_widget(
            Paragraph::new(data::printable(&lines))
                .block(Block::bordered().title(format!(" output ({} lines) ", output.len()))),
            right,
        );

        let status = match (&self.report, &self.exported) {
            (_, Some(path)) => format!("exported: {path}"),
            (Some(_), None) => String::new(),
            (None, None) => "destructive procedures are skipped in run-all".into(),
        };
        super::hint_bar(
            frame,
            bar,
            &format!("{}   {status}", keys::bar("?", &self.keys())),
        );
    }
}

fn export(report: &SectionReport) -> String {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        });
    let Some(base) = base else {
        return "no HOME".into();
    };
    let dir = base.join("consolier/reports");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return e.to_string();
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!(
        "{ts}-{}.md",
        report.section.replace([' ', '/'], "_")
    ));
    match std::fs::write(&path, consolier_core::section_to_markdown(report)) {
        Ok(()) => path.display().to_string(),
        Err(e) => e.to_string(),
    }
}
