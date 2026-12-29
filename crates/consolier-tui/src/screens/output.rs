//! The panels a procedure declares under `output`, shown when a run finishes.

use consolier_core::{Redactor, Report, StepReport, Verdict};
use consolier_spec::{OUTPUT_WIDGETS, OutputSpec};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Cell, Gauge, Paragraph, Row, Table, TableState, Wrap};
use serde_json::Value;

use super::run::Scroll;
use super::view::{TreeLimits, tree_lines};
use crate::data;
use crate::theme;

/// Unlike in a view, the whole tree can be scrolled through. The depth is
/// more than parsed JSON can have.
const TREE: TreeLimits = TreeLimits {
    depth: 200,
    lines: 20_000,
};

/// As many columns as stay readable side by side.
const MAX_COLUMNS: usize = 8;

enum Body {
    /// Why there is nothing to show.
    Message(String),
    Table {
        /// Empty for key/value pairs.
        columns: Vec<String>,
        /// How many columns the data has.
        all_columns: usize,
        rows: Vec<Vec<String>>,
        state: TableState,
    },
    Lines(Vec<String>, Scroll),
    Prose(Prose),
    Gauge(f64),
}

/// Text whose long lines are wrapped.
struct Prose {
    lines: Vec<String>,
    /// `lines` wrapped to `width`.
    wrapped: Vec<String>,
    width: usize,
    scroll: Scroll,
}

struct Panel {
    title: String,
    body: Body,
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
        match self.panels.get_mut(self.focus).map(|p| &mut p.body) {
            Some(Body::Lines(lines, position)) => scroll(position, lines.len()),
            Some(Body::Prose(text)) => scroll(&mut text.scroll, text.wrapped.len()),
            Some(Body::Table { rows, state, .. }) => {
                // The same keys select a row; the table scrolls to it.
                let mut position = Scroll::At(state.selected().unwrap_or(0));
                scroll(&mut position, rows.len());
                let last = rows.len().saturating_sub(1);
                state.select(Some(match position {
                    Scroll::At(row) => row.min(last),
                    Scroll::Top => 0,
                    Scroll::Tail => last,
                }));
            }
            _ => {}
        }
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect) {
        let heights = self.panels.iter().map(|p| match p.body {
            Body::Message(_) => Constraint::Length(4),
            Body::Gauge(_) => Constraint::Length(3),
            _ => Constraint::Fill(1),
        });
        let areas = Layout::vertical(heights).split(area);
        let several = self.has_several();
        for (i, (panel, area)) in self.panels.iter_mut().zip(areas.iter()).enumerate() {
            let focused = several && i == self.focus;
            panel.render(frame, *area, focused);
        }
    }
}

impl Panel {
    fn render(&mut self, frame: &mut Frame, area: Rect, focused: bool) {
        let mut block = Block::bordered();
        if focused {
            block = block.border_style(Style::default().fg(theme::accent()));
        }
        let title = &self.title;
        match &mut self.body {
            Body::Message(text) => frame.render_widget(
                Paragraph::new(text.as_str())
                    .style(theme::token_style("warn"))
                    .wrap(Wrap { trim: false })
                    .block(block.title(format!(" {title} "))),
                area,
            ),
            Body::Table {
                columns,
                all_columns,
                rows,
                state,
            } => {
                let count = rows.len();
                if *all_columns > columns.len() {
                    // Below the table: the title may be cut off.
                    let shown = columns.len();
                    block = block.title_bottom(format!(" {shown} of {all_columns} columns "));
                }
                let pairs = columns.is_empty();
                let rows = rows.iter().map(|cells| {
                    Row::new(cells.iter().enumerate().map(|(i, text)| {
                        let cell = Cell::from(text.as_str());
                        if pairs && i == 0 {
                            cell.style(theme::title_style())
                        } else {
                            cell
                        }
                    }))
                });
                let table = if pairs {
                    Table::new(rows, [Constraint::Percentage(35), Constraint::Fill(1)])
                        .block(block.title(format!(" {title} ")))
                } else {
                    let header = columns.iter().map(|c| Cell::from(c.as_str()));
                    Table::new(rows, vec![Constraint::Fill(1); columns.len()])
                        .header(Row::new(header).style(theme::title_style()))
                        .block(block.title(format!(" {title} ({count}) ")))
                };
                let table = table.row_highlight_style(theme::selected_style());
                frame.render_stateful_widget(table, area, state);
            }
            Body::Lines(lines, scroll) => {
                let visible = area.height.saturating_sub(2) as usize;
                let shown = scroll.window(lines.len(), visible);
                let title = format!(" {title} ({} lines) ", lines.len());
                frame.render_widget(
                    Paragraph::new(lines[shown].join("\n")).block(block.title(title)),
                    area,
                );
            }
            Body::Prose(text) => {
                let width = area.width.saturating_sub(2).max(1) as usize;
                if text.width != width {
                    text.width = width;
                    let lines = text.lines.iter();
                    text.wrapped = lines.flat_map(|l| data::wrap(l, width)).collect();
                }
                let visible = area.height.saturating_sub(2) as usize;
                let shown = text.scroll.window(text.wrapped.len(), visible);
                let title = format!(" {title} ");
                frame.render_widget(
                    Paragraph::new(text.wrapped[shown].join("\n")).block(block.title(title)),
                    area,
                );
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
        lines.iter().map(|line| redact.redact_str(line)).collect()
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
            Body::Table {
                columns: masked(columns),
                all_columns,
                // A cell can hold a whole object, with its keys.
                rows: rows.into_iter().map(masked).collect(),
                state: TableState::default().with_selected(0),
            }
        }
        "keyvalue" => {
            let pairs = data::as_pairs(&value);
            if pairs.is_empty() {
                return Err(empty());
            }
            Body::Table {
                columns: vec![],
                all_columns: 0,
                rows: pairs.into_iter().map(|(k, v)| masked(vec![k, v])).collect(),
                state: TableState::default().with_selected(0),
            }
        }
        "gauge" => Body::Gauge(
            data::as_number(&value).ok_or_else(|| format!("{} is not a number", spec.from))?,
        ),
        "tree" => {
            let mut lines = Vec::new();
            tree_lines(&value, 0, TREE, &mut lines, redact);
            if lines.is_empty() {
                return Err(empty());
            }
            if lines.len() > TREE.lines {
                lines.truncate(TREE.lines);
                lines.push("… (the rest is left out)".into());
            }
            Body::Lines(lines, Scroll::Top)
        }
        widget => {
            let lines = masked(data::as_lines(&value));
            if lines.is_empty() {
                return Err(empty());
            }
            if widget == "log" {
                Body::Lines(lines, Scroll::Tail)
            } else {
                Body::Prose(Prose {
                    lines,
                    wrapped: Vec::new(),
                    width: 0,
                    scroll: Scroll::Top,
                })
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
