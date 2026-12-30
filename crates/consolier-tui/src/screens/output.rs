//! The panels a procedure declares under `output`, shown when a run finishes.

use consolier_core::{Redactor, Report, StepReport, Verdict};
use consolier_spec::{OUTPUT_WIDGETS, OutputSpec};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Cell, Gauge, Padding, Paragraph, Row, Table, TableState, Wrap};
use serde_json::Value;

use super::columns;
use super::markdown::Markdown;
use super::run::Scroll;
use super::tree::Tree;
use crate::data;
use crate::links::Links;
use crate::theme;

/// As many columns as stay readable side by side.
const MAX_COLUMNS: usize = 8;

/// A longer cell does not push the columns after it out of the pane.
const MAX_CELL: usize = 30;

const MAX_FACT_LINES: usize = 3;

pub enum Body {
    /// Why there is nothing to show.
    Message(String),
    Table(TableBody),
    Tree(Tree),
    Lines(Vec<String>, Scroll),
    Prose(Prose),
    Markdown(Markdown, Scroll),
    Gauge(f64),
}

#[derive(Default)]
pub struct TableBody {
    /// Empty for key/value pairs.
    pub columns: Vec<String>,
    /// How wide each column wants to be.
    pub widths: Vec<u16>,
    /// Leave out the last columns when there is no room for all of them.
    pub drops_columns: bool,
    /// How many columns the data has.
    pub all_columns: usize,
    pub rows: Vec<Vec<String>>,
    /// How many rows the data has.
    pub all_rows: usize,
    /// Anything else to know about what is left out.
    pub note: Option<&'static str>,
    pub state: TableState,
}

/// Text whose long lines are wrapped.
pub struct Prose {
    lines: Vec<String>,
    /// `lines` wrapped to `width`, and which line each one is from.
    wrapped: Vec<(usize, String)>,
    width: usize,
    scroll: Scroll,
}

pub struct Panel {
    pub title: String,
    /// Shown above the body, if there are any.
    pub facts: String,
    pub body: Body,
}

#[derive(Default)]
pub struct OutputPanels {
    panels: Vec<Panel>,
    focus: usize,
}

impl OutputPanels {
    /// Results in the report are already masked. `redact` is for object keys,
    /// which become visible as column names.
    pub fn new(outputs: &[OutputSpec], report: &Report, redact: &Redactor) -> Self {
        let panels = outputs
            .iter()
            .map(|spec| Panel {
                title: redact.redact_str(&spec.from),
                facts: String::new(),
                body: body(spec, report, redact)
                    .unwrap_or_else(|why| Body::Message(redact.redact_str(&why))),
            })
            .collect();
        OutputPanels { panels, focus: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.panels.is_empty()
    }

    pub fn has_several(&self) -> bool {
        self.panels.len() > 1
    }

    pub fn focus_next(&mut self) {
        self.focus = (self.focus + 1) % self.panels.len().max(1);
    }

    pub fn scroll(&mut self, scroll: impl FnOnce(&mut Scroll, usize)) {
        if let Some(panel) = self.focused() {
            panel.scroll(scroll);
        }
    }

    pub fn focused(&mut self) -> Option<&mut Panel> {
        self.panels.get_mut(self.focus)
    }

    /// Whether the keys go to a tree.
    pub fn is_tree(&self) -> bool {
        let focused = self.panels.get(self.focus);
        focused.is_some_and(|panel| matches!(panel.body, Body::Tree(_)))
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, links: &mut Links) {
        let heights = self.panels.iter().map(|p| match p.body {
            Body::Message(_) => Constraint::Length(4),
            Body::Gauge(_) => Constraint::Length(3),
            _ => Constraint::Fill(1),
        });
        let areas = Layout::vertical(heights).split(area);
        let several = self.has_several();
        for (i, (panel, area)) in self.panels.iter_mut().zip(areas.iter()).enumerate() {
            let focused = several && i == self.focus;
            panel.render(frame, *area, focused, links);
        }
    }
}

impl Panel {
    pub fn scroll(&mut self, scroll: impl FnOnce(&mut Scroll, usize)) {
        match &mut self.body {
            Body::Lines(lines, position) => scroll(position, lines.len()),
            Body::Prose(text) => scroll(&mut text.scroll, text.wrapped.len()),
            Body::Markdown(text, position) => scroll(position, text.len()),
            Body::Table(TableBody { rows, state, .. }) => {
                let selected = select(state.selected(), rows.len(), scroll);
                state.select(Some(selected));
            }
            Body::Tree(tree) => tree.scroll(scroll),
            Body::Message(_) | Body::Gauge(_) => {}
        }
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, focused: bool, links: &mut Links) {
        let mut block = Block::bordered();
        if focused {
            block = block.border_style(Style::default().fg(theme::accent()));
        }
        if !self.facts.is_empty() {
            // Leave at least half the pane to the body.
            let inner = block.inner(area);
            let mut lines = data::wrap(&self.facts, inner.width.max(1) as usize);
            let shown = MAX_FACT_LINES.min(inner.height as usize / 2);
            if lines.len() > shown {
                lines.truncate(shown);
                if let Some(last) = lines.last_mut() {
                    let mut cut = data::wrap(last, inner.width.saturating_sub(1).max(1) as usize);
                    *last = format!("{}…", cut.swap_remove(0).trim_end());
                }
            }
            let height = lines.len() as u16;
            let facts = Paragraph::new(lines.join("\n")).style(theme::title_style());
            let facts_area = Rect { height, ..inner };
            frame.render_widget(facts, facts_area);
            links.find(frame.buffer_mut(), facts_area, &self.facts);
            block = block.padding(Padding::top(height));
        }
        let title = &self.title;
        let inner = block.inner(area);
        let visible = inner.height as usize;
        match &mut self.body {
            Body::Message(text) => {
                let text = data::printable(text);
                frame.render_widget(
                    Paragraph::new(text.as_ref())
                        .style(theme::token_style("warn"))
                        .wrap(Wrap { trim: false })
                        .block(block.title(format!(" {title} "))),
                    area,
                );
                links.find(frame.buffer_mut(), inner, &text);
            }
            Body::Table(table) => table.render(frame, area, block, title, links),
            Body::Tree(tree) => {
                tree.render(frame, area, block.title(format!(" {title} ")), links);
            }
            Body::Lines(lines, scroll) => {
                let shown = scroll.window(lines.len(), visible);
                let title = format!(" {title} ({} lines) ", lines.len());
                frame.render_widget(
                    Paragraph::new(lines[shown.clone()].join("\n")).block(block.title(title)),
                    area,
                );
                let shown = lines[shown].iter().map(String::as_str);
                links.find_lines(frame.buffer_mut(), inner, shown);
            }
            Body::Prose(text) => {
                let width = inner.width.max(1) as usize;
                if text.width != width {
                    text.width = width;
                    let lines = text.lines.iter().enumerate();
                    let wrap = |(i, l): (usize, &String)| {
                        data::wrap(l, width).into_iter().map(move |l| (i, l))
                    };
                    text.wrapped = lines.flat_map(wrap).collect();
                }
                let shown = text.scroll.window(text.wrapped.len(), visible);
                let title = format!(" {title} ");
                let (from, shown): (Vec<usize>, Vec<&str>) = text.wrapped[shown]
                    .iter()
                    .map(|(from, line)| (*from, line.as_str()))
                    .unzip();
                frame.render_widget(
                    Paragraph::new(shown.join("\n")).block(block.title(title)),
                    area,
                );
                if let (Some(first), Some(last)) = (from.first(), from.last()) {
                    // There can be many more lines than these.
                    let whole = text.lines[*first..=*last].join("\n");
                    links.find(frame.buffer_mut(), inner, &whole);
                }
            }
            Body::Markdown(text, scroll) => {
                let lines = text.lines(inner.width as usize);
                let shown = scroll.window(lines.len(), visible);
                let block = block.title(format!(" {title} "));
                let paragraph = Paragraph::new(lines[shown.clone()].to_vec());
                frame.render_widget(paragraph.block(block), area);
                text.find_links(shown, frame.buffer_mut(), inner, links);
            }
            Body::Gauge(percent) => frame.render_widget(
                Gauge::default()
                    .ratio(data::ratio(*percent, 100.0))
                    .label(format!("{percent:.1}"))
                    .block(block.title(format!(" {title} "))),
                area,
            ),
        }
    }
}

/// The selected line after a scroll key; the pane scrolls to it.
pub fn select(
    selected: Option<usize>,
    len: usize,
    scroll: impl FnOnce(&mut Scroll, usize),
) -> usize {
    let mut position = Scroll::At(selected.unwrap_or(0));
    scroll(&mut position, len);
    let last = len.saturating_sub(1);
    match position {
        Scroll::At(line) => line.min(last),
        Scroll::Top => 0,
        Scroll::Tail => last,
    }
}

impl TableBody {
    fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        block: Block,
        title: &str,
        links: &mut Links,
    ) {
        let inner = block.inner(area);
        let room = inner.width;
        let columns = &self.columns[..self.fitting(room)];
        let widths = columns::share(&self.widths[..columns.len()], room);
        let mut notes: Vec<String> = self.note.iter().map(|n| n.to_string()).collect();
        if self.all_columns > columns.len() {
            notes.push(format!("{} of {} columns", columns.len(), self.all_columns));
        }
        let count = self.rows.len();
        if self.all_rows > count {
            notes.push(format!("first {count} of {} rows", self.all_rows));
        }
        let mut block = block;
        if !notes.is_empty() {
            // Below the table: the title may be cut off.
            block = block.title_bottom(format!(" {} ", notes.join(" · ")));
        }
        let pairs = self.columns.is_empty();
        let rows = self.rows.iter().map(|cells| {
            let shown = if pairs { cells.len() } else { columns.len() };
            Row::new(cells.iter().take(shown).enumerate().map(|(i, text)| {
                if !pairs {
                    return Cell::from(columns::cut(text, widths[i]));
                }
                let cell = Cell::from(text.as_str());
                match i {
                    0 => cell.style(theme::title_style()),
                    _ => cell,
                }
            }))
        });
        let table = if pairs {
            Table::new(rows, columns::PAIRS).block(block.title(format!(" {title} ")))
        } else {
            let names = columns.iter().zip(&widths);
            let header = names.map(|(name, width)| Cell::from(columns::cut(name, *width)));
            Table::new(rows, widths.iter().map(|w| Constraint::Length(*w)))
                .header(Row::new(header).style(theme::title_style()))
                .block(block.title(format!(" {title} ({count}) ")))
        };
        let table = table.row_highlight_style(theme::selected_style());
        frame.render_stateful_widget(table, area, &mut self.state);
        let shown = self.rows.iter().skip(self.state.offset());
        if pairs {
            let buffer = frame.buffer_mut();
            columns::find_links_in_rows(links, buffer, inner, &columns::PAIRS, shown);
        } else {
            columns::find_links(links, frame.buffer_mut(), inner, &widths, shown);
        }
    }

    /// How many columns fit side by side, at least one.
    fn fitting(&self, width: u16) -> usize {
        if !self.drops_columns {
            return self.columns.len();
        }
        let mut left = width as usize + 1;
        let fits = self.widths.iter().take(MAX_COLUMNS).take_while(|w| {
            let needed = usize::from(**w).min(MAX_CELL) + 1;
            let fits = needed <= left;
            left = left.saturating_sub(needed);
            fits
        });
        fits.count().max(1)
    }
}

impl Body {
    pub fn pairs(rows: Vec<Vec<String>>) -> Body {
        Body::Table(TableBody {
            all_rows: rows.len(),
            rows,
            state: TableState::default().with_selected(0),
            ..TableBody::default()
        })
    }

    pub fn tree(value: &Value, redact: &Redactor) -> Body {
        Body::Tree(Tree::new(value, redact))
    }

    pub fn prose(lines: Vec<String>) -> Body {
        Body::Prose(Prose {
            lines,
            wrapped: Vec::new(),
            width: 0,
            scroll: Scroll::Top,
        })
    }
}

/// The content of one panel, or why it has none.
fn body(spec: &OutputSpec, report: &Report, redact: &Redactor) -> Result<Body, String> {
    if !OUTPUT_WIDGETS.contains(&spec.widget.as_str()) {
        return Err(format!(
            "widget {:?} cannot be shown here; use one of: {}",
            spec.widget,
            OUTPUT_WIDGETS.join(", ")
        ));
    }
    // Masked again after jq, which can turn an object key into a value.
    let mut value = resolve(&spec.from, &report.steps)?;
    redact.redact_value(&mut value);
    let masked = |lines: Vec<String>| -> Vec<String> {
        let lines = lines.iter().map(|line| redact.redact_str(line));
        lines.map(|l| data::printable(&l).into_owned()).collect()
    };
    let empty = || format!("{} is empty", spec.from);
    Ok(match spec.widget.as_str() {
        "table" => {
            // From every row: a key may be missing in the first.
            let mut columns: Vec<String> = Vec::new();
            for row in value.as_array().into_iter().flatten() {
                for key in row.as_object().into_iter().flat_map(|row| row.keys()) {
                    if !columns.contains(key) {
                        columns.push(key.clone());
                    }
                }
            }
            let all_columns = columns.len();
            columns.truncate(MAX_COLUMNS);
            let (columns, rows, _) = data::table_rows(&value, &columns);
            if rows.is_empty() {
                return Err(empty());
            }
            let columns = masked(columns);
            // A cell can hold a whole object, with its keys.
            let rows: Vec<Vec<String>> = rows.into_iter().map(masked).collect();
            Body::Table(TableBody {
                widths: columns::all_wanted(&columns, &rows),
                columns,
                all_columns,
                all_rows: rows.len(),
                rows,
                state: TableState::default().with_selected(0),
                ..TableBody::default()
            })
        }
        "keyvalue" => {
            let pairs = data::as_pairs(&value);
            if pairs.is_empty() {
                return Err(empty());
            }
            Body::pairs(pairs.into_iter().map(|(k, v)| masked(vec![k, v])).collect())
        }
        "gauge" => Body::Gauge(
            data::as_number(&value).ok_or_else(|| format!("{} is not a number", spec.from))?,
        ),
        "tree" => match Body::tree(&value, redact) {
            Body::Tree(tree) if tree.is_empty() => return Err(empty()),
            tree => tree,
        },
        "markdown" => {
            let text = Markdown::from_value(&value, redact);
            if text.is_empty() {
                return Err(empty());
            }
            Body::Markdown(text, Scroll::Top)
        }
        widget => {
            let lines = masked(data::as_lines(&value));
            if lines.is_empty() {
                return Err(empty());
            }
            if widget == "log" {
                Body::Lines(lines, Scroll::Tail)
            } else {
                Body::prose(lines)
            }
        }
    })
}

/// The value of `step-id [| jq]`. Unlike in a view, a jq error is reported:
/// the data will not change, so an empty panel would stay unexplained.
fn resolve(from: &str, steps: &[StepReport]) -> Result<Value, String> {
    let (id, jq) = match from.split_once('|') {
        Some((id, jq)) => (id.trim(), Some(jq)),
        None => (from.trim(), None),
    };
    let step = steps
        .iter()
        .find(|s| s.id.as_deref() == Some(id))
        .ok_or_else(|| format!("there is no step {id:?}"))?;
    let because = |what: &str| match &step.message {
        Some(message) => format!("{what}: {message}"),
        None => what.to_string(),
    };
    if step.verdict == Verdict::Skip {
        return Err(because(&format!("step {id:?} was skipped")));
    }
    let value = match jq {
        None => step.result.clone(),
        Some(jq) => {
            // Validation accepts `$selected`, which only views can fill.
            let program = format!("0 as $selected | ({jq})");
            match consolier_expr::jq_eval(&program, &step.result) {
                Ok(mut out) if out.len() == 1 => out.remove(0),
                Ok(out) if out.is_empty() => Value::Null,
                Ok(out) => Value::Array(out),
                Err(_) if step.verdict.is_bad() => {
                    return Err(because(&format!("step {id:?} failed")));
                }
                Err(e) => return Err(format!("jq error: {e}")),
            }
        }
    };
    match value {
        Value::Null if step.verdict.is_bad() => Err(because(&format!("step {id:?} failed"))),
        Value::Null => Err(format!("{from} returned nothing")),
        value => Ok(value),
    }
}
