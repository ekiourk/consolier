use consolier_core::{Redactor, Report, RunEvent, StepReport, Verdict};
use consolier_spec::{OutputSpec, Procedure};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, Paragraph};
use serde_json::Value;
use std::borrow::Cow;

use super::keys::{self, Key};
use super::output::{Body, OutputPanels, Panel};
use super::tree::Tree;
use super::{json, result};
use crate::app::Nav;
use crate::data::{self, wrap};
use crate::links::Links;
use crate::theme;

/// The visible window of a scrollback: `scroll` is the index one past the
/// last visible line (`None` = follow the tail). The window never shrinks:
/// scrolling up stops once the top is visible.
pub fn scroll_window(scroll: Option<usize>, len: usize, visible: usize) -> (usize, usize) {
    let floor = visible.min(len);
    let end = scroll.unwrap_or(len).clamp(floor, len);
    (end.saturating_sub(visible), end)
}

/// Where a scrollback is; `At` is the index one past the last visible line.
#[derive(Clone, Copy, PartialEq)]
pub enum Scroll {
    Top,
    At(usize),
    /// Follow the newest line.
    Tail,
}

impl Scroll {
    /// The visible lines. Keeps the stored position inside the same bounds,
    /// so repeated key presses beyond the top do not accumulate.
    pub fn window(&mut self, len: usize, visible: usize) -> std::ops::Range<usize> {
        let at = match self {
            Scroll::Top => Some(0),
            Scroll::At(end) => Some(*end),
            Scroll::Tail => None,
        };
        let (start, end) = scroll_window(at, len, visible);
        if at.is_some() {
            *self = Scroll::At(end);
        }
        start..end
    }

    fn up(&mut self, len: usize) {
        *self = match self {
            Scroll::Top => Scroll::Top,
            Scroll::At(end) => Scroll::At(end.saturating_sub(1)),
            Scroll::Tail => Scroll::At(len.saturating_sub(1)),
        };
    }

    fn down(&mut self, len: usize) {
        *self = match self {
            Scroll::Top if len > 1 => Scroll::At(1),
            Scroll::At(end) if *end + 1 < len => Scroll::At(*end + 1),
            _ => Scroll::Tail,
        };
    }
}

struct StepRow {
    name: String,
    /// The connector, when the step has one and keeps its result as it is.
    kind: Option<&'static str>,
    /// Positions of this step's lines in the output.
    lines: Vec<usize>,
    report: Option<StepReport>,
    /// The result as indented JSON, shown for steps that print nothing.
    result: Vec<String>,
    /// The result drawn by its shape.
    formatted: Option<Panel>,
    /// `formatted` does not take the latest lines or report into account.
    stale: bool,
    /// Show the printed lines or JSON although there is a formatted result.
    raw: bool,
}

/// What the right-hand pane shows.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// The panels declared under `output`.
    Output,
    /// Everything all steps printed.
    Log,
    Step(usize),
}

pub struct RunScreen {
    procedure: String,
    outputs: Vec<OutputSpec>,
    panels: OutputPanels,
    steps: Vec<StepRow>,
    current: Option<usize>,
    output: Vec<String>,
    /// `None` until the user picks something: then `automatic` decides.
    shown: Option<Shown>,
    /// `None` until the user scrolls.
    scroll: Option<Scroll>,
    report: Option<Report>,
    cancelled: bool,
    params: Value,
    redact: Redactor,
    pub links: Links,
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
            .enumerate()
            .map(|(i, s)| StepRow {
                name: s.id.clone().unwrap_or_else(|| format!("step #{}", i + 1)),
                kind: match s.transform {
                    None => s.call_kinds().first().copied(),
                    Some(_) => None,
                },
                lines: Vec::new(),
                report: None,
                result: Vec::new(),
                formatted: None,
                stale: false,
                raw: false,
            })
            .collect();
        RunScreen {
            procedure: procedure.name.clone(),
            outputs: procedure.output.clone(),
            panels: OutputPanels::default(),
            steps,
            current: None,
            output: Vec::new(),
            shown: None,
            scroll: None,
            report: None,
            cancelled: false,
            params,
            redact: redact.clone(),
            links: Links::default(),
        }
    }

    pub fn on_run_event(&mut self, ev: RunEvent) {
        match ev {
            RunEvent::StepStarted { index, .. } => self.current = Some(index),
            RunEvent::Output { step, line } => {
                if let Some(row) = self.steps.get_mut(step) {
                    row.lines.push(self.output.len());
                    row.stale = true;
                }
                self.output.push(line);
            }
            RunEvent::StepFinished(report) => self.finish_step(report),
            RunEvent::Finished { .. } => {}
        }
    }

    fn finish_step(&mut self, report: StepReport) {
        let reading = matches!(self.scroll, Some(Scroll::Top | Scroll::At(_)))
            && self.shown() == Shown::Step(report.index);
        let Some(row) = self.steps.get_mut(report.index) else {
            return;
        };
        if row.report.is_some() {
            return;
        }
        if !report.result.is_null() {
            let json = serde_json::to_string_pretty(&report.result).unwrap_or_default();
            let lines = json.lines().map(|l| self.redact.redact_str(l));
            row.result = lines.collect();
        }
        // Why it failed may only be in what the formatted result leaves out.
        // And someone reading further up is not moved to something else.
        row.raw = report.verdict.is_bad() || reading;
        row.stale = true;
        row.report = Some(report);
    }

    /// Lines may still arrive after a step has finished, so what suits its
    /// result is decided when needed.
    fn format_results(&mut self) {
        for row in self.steps.iter_mut().filter(|row| row.stale) {
            let Some(report) = &row.report else {
                continue;
            };
            row.stale = false;
            let printed = row.lines.iter().map(|line| self.output[*line].as_str());
            let printed: Vec<&str> = printed.collect();
            row.formatted = result::panel(&row.name, row.kind, report, &printed, &self.redact);
        }
    }

    pub fn finished(&self) -> bool {
        self.report.is_some()
    }

    pub fn on_done(&mut self, report: Report) {
        match self.scroll {
            // Someone is reading further up: leave them there.
            Some(Scroll::Top | Scroll::At(_)) => self.shown = Some(self.shown()),
            _ if self.shown.is_none() => self.scroll = None,
            _ => {}
        }
        // Steps skipped after a failure are only in the report.
        for step in &report.steps {
            self.finish_step(step.clone());
        }
        self.panels = OutputPanels::new(&self.outputs, &report, &self.redact);
        self.report = Some(report);
        self.current = None;
    }

    /// What to show until the user picks something.
    fn automatic(&self) -> Shown {
        let Some(report) = &self.report else {
            return Shown::Log;
        };
        if let Some(failed) = report.steps.iter().find(|s| s.verdict.is_bad()) {
            return Shown::Step(failed.index);
        }
        if !self.panels.is_empty() {
            return Shown::Output;
        }
        // Nothing ran, so all there is to show is why.
        if report.verdict == Verdict::Skip
            && let Some(skipped) = report.steps.first()
        {
            return Shown::Step(skipped.index);
        }
        let with_result = report.steps.iter().rfind(|s| !s.result.is_null());
        match with_result {
            Some(step) if self.all_formatted() => Shown::Step(step.index),
            _ => Shown::Log,
        }
    }

    /// Whether nothing was printed that is not also shown formatted.
    fn all_formatted(&self) -> bool {
        let mut steps = self.steps.iter();
        steps.all(|s| s.lines.is_empty() || s.formatted.is_some())
    }

    /// The step whose formatted result is on screen.
    fn formatted_step(&self) -> Option<usize> {
        match self.shown() {
            Shown::Step(i) if self.steps[i].formatted.is_some() && !self.steps[i].raw => Some(i),
            _ => None,
        }
    }

    fn shown(&self) -> Shown {
        self.shown.unwrap_or_else(|| self.automatic())
    }

    fn show(&mut self, shown: Shown) {
        // During a run the overview is not a choice to keep: the declared
        // output only exists once the run finishes.
        let keep = self.finished() || shown != Shown::Log;
        self.shown = keep.then_some(shown);
        self.scroll = None;
    }

    /// The view of the whole run, next to the single steps.
    fn overview(&self) -> Shown {
        if self.panels.is_empty() {
            Shown::Log
        } else {
            Shown::Output
        }
    }

    /// Lines of the selected step or of all steps.
    fn text(&self) -> Vec<&str> {
        match self.shown() {
            Shown::Step(i) if self.steps[i].lines.is_empty() => {
                self.steps[i].result.iter().map(String::as_str).collect()
            }
            Shown::Step(i) => {
                let lines = self.steps[i].lines.iter();
                lines.map(|line| self.output[*line].as_str()).collect()
            }
            _ => self.output.iter().map(String::as_str).collect(),
        }
    }

    fn position(&self) -> Scroll {
        self.scroll.unwrap_or(match self.shown() {
            // Results are read from the start, printed output from the end.
            Shown::Step(i) if self.steps[i].lines.is_empty() => Scroll::Top,
            _ => Scroll::Tail,
        })
    }

    /// The tree the keys go to, if one is on screen.
    fn tree(&mut self) -> Option<&mut Tree> {
        let panel = match self.formatted_step() {
            Some(i) => self.steps[i].formatted.as_mut(),
            None if self.shown() == Shown::Output => self.panels.focused(),
            None => None,
        };
        match &mut panel?.body {
            Body::Tree(tree) => Some(tree),
            _ => None,
        }
    }

    /// Whether the lines on screen are JSON.
    fn is_json(&self) -> bool {
        let Shown::Step(i) = self.shown() else {
            return false;
        };
        // Printed lines have a formatted result only if they are JSON.
        self.steps[i].lines.is_empty() || self.steps[i].formatted.is_some()
    }

    fn scroll_by(&mut self, scroll: impl FnOnce(&mut Scroll, usize)) {
        if self.shown() == Shown::Output {
            self.panels.scroll(scroll);
        } else if let Some(panel) = self
            .formatted_step()
            .and_then(|i| self.steps[i].formatted.as_mut())
        {
            panel.scroll(scroll);
        } else {
            let mut position = self.position();
            scroll(&mut position, self.text().len());
            self.scroll = Some(position);
        }
    }

    pub fn keys(&self) -> Vec<Key> {
        let mut keys = vec![
            match self.report {
                None => Key::new("esc q", "esc cancel", "Cancel the run and go back"),
                Some(_) => Key::new("esc q", "esc back", "Go back"),
            },
            Key::new("← → h l", "←→ steps", "Show the result of another step"),
            Key::new("↑ ↓ j k", "jk scroll", "Scroll"),
            Key::new("home g", "", "Go to the top"),
            Key::new("end G", "", "Go to the end"),
        ];
        let shown = self.shown();
        if !self.panels.is_empty() {
            keys.push(match shown {
                Shown::Output => Key::new("o", "o raw output", "Show everything that was printed"),
                _ => Key::new("o", "o output", "Show the output of the procedure"),
            });
        } else if matches!(shown, Shown::Step(_)) {
            keys.push(Key::new("o", "o all output", "Show what all steps printed"));
        }
        let mut is_tree = shown == Shown::Output && self.panels.is_tree();
        if let Shown::Step(i) = shown
            && let Some(panel) = &self.steps[i].formatted
        {
            let raw = self.steps[i].raw;
            is_tree = !raw && matches!(panel.body, Body::Tree(_));
            keys.push(match raw {
                true => Key::new("r", "r formatted", "Show the result as a table or tree"),
                false => Key::new("r", "r raw", "Show the result as it was printed"),
            });
        }
        if is_tree {
            let does = "Fold or unfold the selected branch";
            keys.push(Key::new("enter", "enter fold", does));
        }
        if shown == Shown::Output && self.panels.has_several() {
            keys.push(Key::new("tab", "tab next panel", "Go to the next panel"));
        }
        keys
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        self.format_results();
        let last = self.steps.len().checked_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if self.report.is_none() && !self.cancelled {
                    // First esc cancels; App sees Back and cancels the token.
                    self.cancelled = true;
                }
                return Nav::Back;
            }
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(Scroll::up),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(Scroll::down),
            KeyCode::Home | KeyCode::Char('g') => self.scroll_by(|s, _| *s = Scroll::Top),
            KeyCode::End | KeyCode::Char('G') => self.scroll_by(|s, _| *s = Scroll::Tail),
            KeyCode::Right | KeyCode::Char('l') => self.show(match self.shown() {
                Shown::Step(i) if Some(i) == last => self.overview(),
                Shown::Step(i) => Shown::Step(i + 1),
                _ => last.map_or(Shown::Log, |_| Shown::Step(0)),
            }),
            KeyCode::Left | KeyCode::Char('h') => self.show(match self.shown() {
                Shown::Step(0) => self.overview(),
                Shown::Step(i) => Shown::Step(i - 1),
                _ => last.map_or(Shown::Log, Shown::Step),
            }),
            KeyCode::Char('o') => self.show(match self.shown() {
                Shown::Output => Shown::Log,
                _ => self.overview(),
            }),
            KeyCode::Enter => {
                if let Some(tree) = self.tree() {
                    tree.toggle();
                }
            }
            KeyCode::Char('r') => {
                if let Shown::Step(i) = self.shown()
                    && self.steps[i].formatted.is_some()
                {
                    self.steps[i].raw = !self.steps[i].raw;
                    // Also keeps this step on screen when the run finishes.
                    self.show(Shown::Step(i));
                }
            }
            KeyCode::Tab if self.shown() == Shown::Output => self.panels.focus_next(),
            _ => {}
        }
        Nav::None
    }

    pub fn render(&mut self, frame: &mut Frame) {
        self.format_results();
        self.links = Links::default();
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(40), Constraint::Fill(1)]).areas(main);

        self.render_steps(frame, left);
        if self.shown() == Shown::Output {
            self.panels.render(frame, right, &mut self.links);
        } else {
            self.render_text(frame, right);
        }

        let hints = keys::bar("?", &self.keys());
        let reports = || self.steps.iter().filter_map(|s| s.report.as_ref());
        let msg = reports()
            .find(|r| r.verdict.is_bad())
            .and_then(|r| r.message.clone())
            .or_else(|| reports().rev().find_map(|r| r.message.clone()))
            .unwrap_or_else(|| format!("params: {}", self.params));
        super::hint_bar(frame, bar, &format!("{hints}   {msg}"));
    }

    fn render_steps(&self, frame: &mut Frame, area: Rect) {
        let muted = Style::default().fg(theme::muted());
        let selected = self.shown();
        let items = self.steps.iter().enumerate().map(|(i, s)| {
            let name = &s.name;
            let line = match &s.report {
                Some(r) => Line::from(vec![
                    Span::styled(format!("{:5} ", r.verdict), theme::verdict_style(r.verdict)),
                    Span::raw(name.clone()),
                    Span::styled(format!("  {}", summary(s.kind, r)), muted),
                ]),
                None if self.current == Some(i) => Line::styled(
                    format!("  ⟳   {name}"),
                    Style::default().fg(theme::accent()),
                ),
                None => Line::styled(format!("      {name}"), muted),
            };
            let item = ListItem::new(line);
            if selected == Shown::Step(i) {
                item.style(theme::selected_style())
            } else {
                item
            }
        });
        let title = match &self.report {
            Some(r) => format!(
                " {} — {} ({:.2}s) ",
                self.procedure,
                r.verdict,
                r.duration.as_secs_f64()
            ),
            None => format!(" {} — running… ", self.procedure),
        };
        frame.render_widget(List::new(items).block(Block::bordered().title(title)), area);
    }

    /// What the selected step says about its verdict, such as why it failed.
    fn message(&self) -> Option<(&str, Verdict)> {
        let Shown::Step(i) = self.shown() else {
            return None;
        };
        let report = self.steps[i].report.as_ref()?;
        Some((report.message.as_deref()?, report.verdict))
    }

    fn render_text(&mut self, frame: &mut Frame, area: Rect) {
        let mut area = area;
        if let Some((message, verdict)) = self.message() {
            let width = area.width.saturating_sub(2).max(1) as usize;
            let message = data::printable(message).into_owned();
            let lines: Vec<String> = message.lines().flat_map(|l| wrap(l, width)).collect();
            // Leave at least half the pane to the output, if there is any.
            let height = match self.text().is_empty() {
                true => area.height,
                false => (lines.len() as u16).saturating_add(2).min(area.height / 2),
            };
            let parts = Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]);
            let [top, rest] = parts.areas(area);
            let block = Block::bordered().title(format!(" {verdict} "));
            let inner = block.inner(top);
            let text = Paragraph::new(lines.join("\n")).block(block);
            frame.render_widget(text.style(theme::verdict_style(verdict)), top);
            self.links.find(frame.buffer_mut(), inner, &message);
            if rest.is_empty() {
                return;
            }
            area = rest;
        }
        if let Some(panel) = self
            .formatted_step()
            .and_then(|i| self.steps[i].formatted.as_mut())
        {
            panel.render(frame, area, false, &mut self.links);
            return;
        }
        let text = self.text();
        let len = text.len();
        let mut position = self.position();
        let shown = position.window(len, area.height.saturating_sub(2) as usize);
        let scrolled = match self.scroll {
            Some(_) if shown.end < len => " (scrolled)",
            _ => "",
        };
        let lines = text[shown.clone()].iter();
        let lines: Vec<Cow<str>> = lines.map(|line| data::printable(line)).collect();
        let title = match self.shown() {
            Shown::Step(i) => {
                let step = &self.steps[i];
                let what = match step.lines.is_empty() && !step.result.is_empty() {
                    true => "result",
                    false => "output",
                };
                format!(" {}: {what} ({len} lines){scrolled} ", step.name)
            }
            _ => format!(" output ({len} lines){scrolled} "),
        };
        let paragraph = if self.is_json() {
            // Printed JSON may be one very long line, so color little more than
            // what is visible: enough to tell whether a name or a text is cut.
            let len = area.width as usize + 200;
            let cut = |line: &Cow<str>| line.chars().take(len).collect::<String>();
            let lines = lines.iter().map(|line| json::colored(&cut(line)));
            Paragraph::new(lines.collect::<Vec<_>>())
        } else {
            Paragraph::new(lines.join("\n"))
        };
        let block = Block::bordered().title(title);
        let inner = block.inner(area);
        frame.render_widget(paragraph.block(block), area);
        let mut links = Links::default();
        let lines = lines.iter().map(AsRef::as_ref);
        links.find_lines(frame.buffer_mut(), inner, lines);
        self.links.append(links);
        if self.scroll.is_some() {
            self.scroll = Some(position);
        }
    }
}

/// A few words on what a finished step found, and how long it took.
fn summary(kind: Option<&str>, report: &StepReport) -> String {
    let result = &report.result;
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let length = |field: &str| result[field].as_array().map(Vec::len);
    let found = match kind {
        // `for_each` collects one result per item.
        Some(_) if result.is_array() => result
            .as_array()
            .map(|items| count(items.len(), "item", "items")),
        Some("exec") => result["exit_code"]
            .as_i64()
            .map(|code| format!("exit {code}")),
        Some("http" | "net") => {
            let status = result["status"].as_u64().map(|s| format!("HTTP {s}"));
            let connected = (result["connected"] == true).then(|| "connected".to_string());
            let days = result["days_until_expiry"].as_i64();
            let addresses = length("addresses").filter(|n| *n > 0);
            status
                .or(connected)
                .or(days.map(|d| format!("{d}d left")))
                .or(addresses.map(|n| count(n, "address", "addresses")))
        }
        Some("sql") if result["success"] == true => length("rows").map(|n| count(n, "row", "rows")),
        Some("kubernetes") => length("items").map(|n| count(n, "item", "items")),
        Some("grpc") => result["status"].as_str().map(String::from),
        _ => None,
    };
    let first_line = |m: &String| m.lines().next().unwrap_or("").to_string();
    let found = found.or(report.message.as_ref().map(first_line));
    let took = report.duration;
    let took = match took.as_millis() {
        // An assert or a skipped step takes no time worth showing.
        _ if kind.is_none() || report.verdict == Verdict::Skip => None,
        ms @ ..1000 => Some(format!("{ms}ms")),
        _ => Some(format!("{:.1}s", took.as_secs_f64())),
    };
    let parts: Vec<String> = [found, took].into_iter().flatten().collect();
    parts.join(" · ")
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
