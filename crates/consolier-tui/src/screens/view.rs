use std::borrow::Cow;
use std::cmp::Ordering;
use std::time::{Instant, SystemTime};

use consolier_core::Redactor;
use consolier_spec::{Direction as SpecDir, LayoutNode, View, Widget, widget_from_exprs};
use indexmap::IndexMap;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{Block, Cell, Gauge, Paragraph, Row, Table, TableState, Wrap};
use serde_json::Value;

use super::columns;
use super::keys::{self, Key};
use super::markdown::Markdown;
use crate::app::Nav;
use crate::data;
use crate::links::Links;
use crate::show;
use crate::theme;

/// How much of a tree is drawn.
#[derive(Clone, Copy)]
struct TreeLimits {
    depth: usize,
    lines: usize,
}

/// A view shows only the first screenful.
const VIEW_TREE: TreeLimits = TreeLimits {
    depth: 7,
    lines: 500,
};

/// JSON as an indented tree, arrays as `[i]`, up to the limits. Object keys
/// are display text here, so they are masked like other drawn strings.
fn tree_lines(
    value: &Value,
    depth: usize,
    limits: TreeLimits,
    out: &mut Vec<String>,
    redact: &Redactor,
) {
    if depth > limits.depth || out.len() > limits.lines {
        return;
    }
    let pad = "  ".repeat(depth);
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let k = redact.redact_str(k);
                match v {
                    Value::Object(_) | Value::Array(_) => {
                        out.push(format!("{pad}▾ {k}"));
                        tree_lines(v, depth + 1, limits, out, redact);
                    }
                    other => out.push(format!("{pad}{k}: {}", crate::data::cell(other))),
                }
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                match v {
                    Value::Object(_) | Value::Array(_) => {
                        out.push(format!("{pad}▾ [{i}]"));
                        tree_lines(v, depth + 1, limits, out, redact);
                    }
                    other => out.push(format!("{pad}[{i}]: {}", crate::data::cell(other))),
                }
            }
        }
        other => out.push(format!("{pad}{}", crate::data::cell(other))),
    }
}

pub struct ViewScreen {
    pub view: View,
    /// RAW source values. Logic (status asserts, highlighting, $selected,
    /// filter/sort, row-action prefills) runs on these; widgets mask a
    /// copy at draw time via `redacted`.
    snapshot: IndexMap<String, Value>,
    redact: Redactor,
    last_refresh: Option<Instant>,
    fetching: bool,
    table_state: TableState,
    /// Displayed (filtered/sorted) rows of the focused table, for `row` in action params.
    table_items: Vec<Value>,
    /// Original index of the selected displayed row — what `$selected` binds to.
    selected_original: usize,
    /// Does the focused table declare `filter: true`?
    filterable: bool,
    filter: String,
    filter_editing: bool,
    /// (column index, ascending); seeded from the table's `sort` column.
    sort: Option<(usize, bool)>,
    /// Numeric history per sparkline/chart binding, fed on every snapshot.
    history: std::collections::HashMap<String, Vec<f64>>,
    active_tab: usize,
    tab_count: usize,
    /// Of the first table that is on the screen. 0 without one.
    column_count: usize,
    pub links: Links,
}

impl ViewScreen {
    pub fn new(view: View, redact: &Redactor) -> Self {
        let mut table_state = TableState::default();
        table_state.select(Some(0));
        ViewScreen {
            view,
            snapshot: IndexMap::new(),
            redact: redact.clone(),
            last_refresh: None,
            fetching: true,
            table_state,
            table_items: Vec::new(),
            selected_original: 0,
            filterable: false,
            filter: String::new(),
            filter_editing: false,
            sort: None,
            history: std::collections::HashMap::new(),
            active_tab: 0,
            tab_count: 0,
            column_count: 0,
            links: Links::default(),
        }
    }

    pub fn set_snapshot(&mut self, data: IndexMap<String, Value>) {
        self.snapshot = data;
        self.last_refresh = Some(Instant::now());
        self.fetching = false;
        let layout = self.view.layout.clone();
        self.feed_history(&layout);
    }

    /// A redacted copy of a resolved value, for drawing only. Resolving
    /// against the raw snapshot first keeps jq logic (`select(...)`,
    /// `$selected`, highlight conditions) operating on real values.
    fn redacted(&self, value: &Value) -> Value {
        let mut shown = value.clone();
        self.redact.redact_value(&mut shown);
        shown
    }

    /// Push the current value of every sparkline/chart binding into history.
    fn feed_history(&mut self, node: &LayoutNode) {
        if let Some(w) = &node.widget {
            match w {
                Widget::Sparkline { from, history } | Widget::Chart { from, history } => {
                    let cap = history.unwrap_or(240).max(2) as usize;
                    if let Some(n) = data::as_number(&data::resolve_from(from, &self.snapshot, 0)) {
                        let series = self.history.entry(from.clone()).or_default();
                        series.push(n);
                        let excess = series.len().saturating_sub(cap);
                        if excess > 0 {
                            series.drain(..excess);
                        }
                    }
                }
                Widget::Tabs { tabs } => {
                    for t in tabs.clone() {
                        self.feed_history(&t.layout);
                    }
                }
                _ => {}
            }
        }
        for child in node.children.clone() {
            self.feed_history(&child);
        }
    }

    /// True while the filter line is capturing typed characters.
    pub fn is_typing(&self) -> bool {
        self.filter_editing
    }

    pub fn refresh_due(&mut self, every: std::time::Duration) -> bool {
        if self.fetching {
            return false;
        }
        let due = self.last_refresh.is_none_or(|t| t.elapsed() >= every);
        if due {
            self.fetching = true;
        }
        due
    }

    fn selected(&self) -> usize {
        self.table_state.selected().unwrap_or(0)
    }

    fn selected_row(&self) -> Value {
        self.table_items
            .get(self.selected())
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn can_filter(&self) -> bool {
        self.filterable && self.column_count > 0 && !self.is_action('/')
    }

    /// The view's own actions come before what a key does everywhere else.
    fn is_action(&self, key: char) -> bool {
        let key = key.to_string();
        self.view.actions.iter().any(|a| a.key == key)
    }

    /// `doc` gives the description of a procedure.
    pub fn keys(&self, doc: impl Fn(&str) -> Option<String>) -> Vec<Key> {
        if self.filter_editing {
            return vec![
                Key::new(
                    "",
                    "type to filter",
                    "Type to show only the rows with this text",
                ),
                Key::new(
                    "enter",
                    "enter keep",
                    "Keep the filter and go back to the rows",
                ),
                Key::new("esc", "esc clear", "Clear the filter"),
            ];
        }
        let mut keys = match self.filter.is_empty() {
            true => vec![Key::new("esc q", "esc back", "Go back")],
            false => vec![
                Key::new("esc", "esc clear filter", "Clear the filter"),
                Key::new("q", "", "Go back"),
            ],
        };
        let has_rows = self.column_count > 0 && !self.table_items.is_empty();
        if has_rows {
            keys.push(Key::new("↑ ↓ j k", "jk move", "Select another row"));
        }
        if !self.is_action('r') {
            // As wide as the other, so that the bar does not move.
            let short = if self.fetching {
                "⟳ refresh"
            } else {
                "r refresh"
            };
            keys.push(Key::new("r", short, "Fetch the data again now"));
        }
        if self.can_filter() {
            keys.push(Key::new(
                "/",
                "/ filter",
                "Show only the rows with some text",
            ));
        }
        if has_rows && !self.is_action('s') {
            let turns = !self.is_action('S');
            let short = if turns { "s/S sort" } else { "s sort" };
            keys.push(Key::new("s", short, "Sort by the next column"));
            if turns {
                keys.push(Key::new(
                    "S",
                    "",
                    "Turn the order of the sorted column around",
                ));
            }
        } else if has_rows && self.sort.is_some() && !self.is_action('S') {
            let does = "Turn the order of the sorted column around";
            keys.push(Key::new("S", "S sort", does));
        }
        if self.tab_count > 0 {
            keys.push(Key::new("tab", "tab next tab", "Go to the next tab"));
        }
        let actions = &self.view.actions;
        for (i, action) in actions.iter().enumerate() {
            if consolier_spec::unreachable_action(actions, i).is_some() {
                continue;
            }
            let short = format!("{} {}", action.key, action.run);
            let own = action.doc.clone();
            let doc = own.or_else(|| doc(&action.run)).unwrap_or_default();
            let does = match doc.lines().next() {
                Some(first) => format!("{}: {first}", action.run),
                None => action.run.clone(),
            };
            keys.push(Key::new(&action.key, &short, &does));
        }
        keys
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        if self.filter_editing {
            match key.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.filter_editing = false;
                }
                KeyCode::Enter => self.filter_editing = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            self.table_state.select(Some(0));
            return Nav::None;
        }
        match key.code {
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                return Nav::None;
            }
            KeyCode::Esc | KeyCode::Char('q') => return Nav::Back,
            KeyCode::Char('/') if self.can_filter() => {
                self.filter_editing = true;
                return Nav::None;
            }
            KeyCode::Char('s') if !self.table_items.is_empty() && !self.is_action('s') => {
                let cols = self.column_count;
                self.sort = Some(match self.sort {
                    None => (0, true),
                    Some((i, asc)) if i + 1 < cols => (i + 1, asc),
                    Some((_, asc)) => (0, asc),
                });
                return Nav::None;
            }
            KeyCode::Char('S') if !self.is_action('S') => {
                if let Some((i, asc)) = self.sort {
                    self.sort = Some((i, !asc));
                }
                return Nav::None;
            }
            KeyCode::Tab if self.tab_count > 0 => {
                self.active_tab = (self.active_tab + 1) % self.tab_count;
                return Nav::None;
            }
            KeyCode::Char('r') if !self.is_action('r') => {
                self.fetching = true;
                return Nav::Refresh;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.table_items.len().saturating_sub(1);
                let i = (self.selected() + 1).min(max);
                self.table_state.select(Some(i));
                return Nav::None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.table_state
                    .select(Some(self.selected().saturating_sub(1)));
                return Nav::None;
            }
            _ => {}
        }
        // View-declared actions: prefill a form with rendered params.
        if let KeyCode::Char(c) = key.code {
            let actions = self.view.actions.clone();
            for action in actions {
                if action.key == c.to_string() {
                    let ctx = serde_json::json!({"row": self.selected_row()});
                    let mut prefill = IndexMap::new();
                    for (k, v) in &action.params {
                        let raw = match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let rendered = consolier_expr::template_render(&raw, &ctx)
                            .unwrap_or_else(|e| format!("<template error: {e}>"));
                        prefill.insert(k.clone(), rendered);
                    }
                    return Nav::OpenForm {
                        procedure: action.run.clone(),
                        prefill,
                        confirm: action.confirm.unwrap_or(false),
                    };
                }
            }
        }
        Nav::None
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());

        let layout = self.view.layout.clone();
        let mut first_table = true;
        self.links = Links::default();
        self.column_count = 0;
        self.render_node(&layout, frame, main, &mut first_table);

        let mut hints = keys::bar("?", &self.keys(|_| None));
        if self.fetching && self.is_action('r') {
            hints.push_str("   ⟳ refreshing…");
        }
        super::hint_bar(frame, bar, &hints);
    }

    fn render_node(
        &mut self,
        node: &LayoutNode,
        frame: &mut Frame,
        area: Rect,
        first_table: &mut bool,
    ) {
        if let Some(widget) = &node.widget {
            self.render_widget(widget, frame, area, first_table);
            return;
        }
        let constraints: Vec<Constraint> = node
            .children
            .iter()
            .map(|c| size_constraint(c.size.as_deref()))
            .collect();
        let dir = match node.direction {
            Some(SpecDir::Horizontal) => ratatui::layout::Direction::Horizontal,
            _ => ratatui::layout::Direction::Vertical,
        };
        let areas = Layout::new(dir, constraints).split(area);
        for (child, child_area) in node.children.iter().zip(areas.iter()) {
            self.render_node(child, frame, *child_area, first_table);
        }
    }

    fn render_widget(
        &mut self,
        widget: &Widget,
        frame: &mut Frame,
        area: Rect,
        first_table: &mut bool,
    ) {
        // `$selected` binds the ORIGINAL source-array index of the focused
        // table's selection — display order changes under filter/sort.
        let selected = self.selected_original;
        let inner = Block::bordered().inner(area);
        // A failed source is the widget's story: show ITS error, not the
        // fallout (empty tables, null-shaped jq results).
        if let Some(expr) = widget_from_exprs(widget).first() {
            let source = expr.split('|').next().unwrap_or("").trim();
            if let Some(base) = self.snapshot.get(source)
                && let Some(err) = data::source_error(base)
            {
                let text = format!("⚠ {}", self.redact.redact_str(&err));
                let text = data::printable(&text);
                frame.render_widget(
                    Paragraph::new(text.as_ref())
                        .style(theme::token_style("warn"))
                        .wrap(Wrap { trim: false })
                        .block(Block::bordered().title(format!(" {source} "))),
                    area,
                );
                self.links.find(frame.buffer_mut(), inner, &text);
                return;
            }
        }
        match widget {
            Widget::Table {
                from,
                columns,
                filter,
                sort,
                highlight,
            } => {
                let raw_value = data::resolve_from(from, &self.snapshot, selected);
                let shown_value = self.redacted(&raw_value);
                let fields: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
                let (cols, mut rows, mut items) = data::table_rows(&raw_value, &fields);
                let (_, mut display_rows, shown_items) = data::table_rows(&shown_value, &fields);
                let now = SystemTime::UNIX_EPOCH.elapsed();
                let now = now.map_or(0.0, |since| since.as_secs_f64());
                // From the masked values, so a secret stays one.
                for (row, item) in display_rows.iter_mut().zip(&shown_items) {
                    for (cell, column) in row.iter_mut().zip(columns) {
                        if let Some(show) = column.show
                            && let Some(value) = item.get(&column.name)
                            && let Some(text) = show::text(show, value, now)
                        {
                            *cell = text;
                        }
                    }
                }
                for cell in display_rows.iter_mut().flatten() {
                    if let Cow::Owned(text) = data::printable(cell) {
                        *cell = text;
                    }
                }
                let names: Vec<String> = cols.iter().map(|c| self.redact.redact_str(c)).collect();
                // From all rows, so that columns stay in place while filtering.
                let wanted = columns::all_wanted(&names, &display_rows);
                let widths = columns::share(&wanted, area.width.saturating_sub(2));
                let total = rows.len();
                let is_focus = *first_table;
                if is_focus {
                    *first_table = false;
                    self.filterable = *filter;
                    self.column_count = cols.len();
                    if self.sort.is_none()
                        && let Some(col) = sort
                        && let Some(i) = cols.iter().position(|c| c == col)
                    {
                        self.sort = Some((i, true));
                    }
                    let mut order: Vec<usize> = (0..rows.len()).collect();
                    if !self.filter.is_empty() {
                        let needle = self.filter.to_lowercase();
                        order.retain(|&i| {
                            let mut cells = rows[i].iter().chain(&display_rows[i]);
                            cells.any(|c| c.to_lowercase().contains(&needle))
                        });
                    }
                    if let Some((col, asc)) = self.sort {
                        let show = columns.get(col).and_then(|c| Some((c, c.show?)));
                        let keys: Vec<SortKey> = std::iter::zip(&rows, &items)
                            .map(|(row, item)| {
                                let special = show.and_then(|(column, show)| {
                                    show::sort_key(show, item.get(&column.name)?, now)
                                });
                                let text = row.get(col).map_or("", String::as_str);
                                SortKey::new(special, text)
                            })
                            .collect();
                        order.sort_by(|&a, &b| {
                            let ord = keys[a].cmp(&keys[b]);
                            if asc { ord } else { ord.reverse() }
                        });
                    }
                    rows = order.iter().map(|&i| rows[i].clone()).collect();
                    items = order.iter().map(|&i| items[i].clone()).collect();
                    display_rows = order.iter().map(|&i| display_rows[i].clone()).collect();
                    let sel = self.selected().min(rows.len().saturating_sub(1));
                    self.table_state.select(Some(sel));
                    self.selected_original = order.get(sel).copied().unwrap_or(0);
                    self.table_items = items.clone();
                }
                let names = names.iter().zip(&widths);
                let header = names.map(|(name, width)| Cell::from(columns::cut(name, *width)));
                let header = Row::new(header).style(theme::title_style());
                let condition = highlight
                    .as_ref()
                    .and_then(|h| Some((consolier_expr::Jq::new(&h.when).ok()?, &h.style)));
                // The table scrolls to show the selected row, so only rows less
                // than its height away can be on the screen.
                let shown_at = if is_focus { self.selected() } else { 0 };
                let height = area.height as usize;
                let near = shown_at.saturating_sub(height)..=shown_at + height;
                let rows: Vec<Row> = display_rows
                    .iter()
                    .enumerate()
                    .map(|(i, cells)| {
                        let selected = is_focus && self.table_state.selected() == Some(i);
                        let cells = cells.iter().zip(&widths).enumerate();
                        let cells = cells.map(|(col, (text, width))| {
                            let cell = Cell::from(columns::cut(text, *width));
                            // The selected row swaps its colors, and yellow
                            // behind the text would make it unreadable.
                            let show = columns.get(col).and_then(|c| c.show);
                            match show.and_then(|show| show::style(show, text)) {
                                Some(style) if !selected => cell.style(style),
                                _ => cell,
                            }
                        });
                        let mut row = Row::new(cells);
                        if let Some((when, style)) = &condition
                            && near.contains(&i)
                            && let Some(item) = items.get(i)
                            && let Ok(out) = when.run(item)
                            && matches!(out.first(), Some(v) if !v.is_null() && *v != Value::Bool(false))
                        {
                            row = row.style(theme::token_style(style));
                        }
                        row
                    })
                    .collect();
                let count = rows.len();
                let mut title = format!(" {from} ({count}/{total}) ");
                if is_focus && (!self.filter.is_empty() || self.filter_editing) {
                    title.push_str(&format!(
                        "/{}{} ",
                        self.filter,
                        if self.filter_editing { "▌" } else { "" }
                    ));
                }
                if let Some((col, asc)) = self.sort
                    && is_focus
                    && let Some(name) = cols.get(col)
                {
                    let name = self.redact.redact_str(name);
                    title.push_str(&format!("↕{name}{} ", if asc { "↑" } else { "↓" }));
                }
                let constraints = widths.iter().map(|w| Constraint::Length(*w));
                let table = Table::new(rows, constraints)
                    .header(header)
                    .row_highlight_style(theme::selected_style())
                    .block(Block::bordered().title(title));
                if is_focus {
                    frame.render_stateful_widget(table, area, &mut self.table_state);
                } else {
                    frame.render_widget(table, area);
                }
                let first = if is_focus {
                    self.table_state.offset()
                } else {
                    0
                };
                let shown = display_rows.iter().skip(first);
                columns::find_links(&mut self.links, frame.buffer_mut(), inner, &widths, shown);
            }
            Widget::Keyvalue { from } => {
                let value = data::resolve_from(from, &self.snapshot, selected);
                let pairs = data::as_pairs(&self.redacted(&value)).into_iter();
                let pairs: Vec<Vec<String>> = pairs
                    .map(|(k, v)| [self.redact.redact_str(&k), v])
                    .map(|pair| {
                        pair.map(|text| data::printable(&text).into_owned())
                            .to_vec()
                    })
                    .collect();
                let rows = pairs.iter().map(|pair| {
                    Row::new([
                        Cell::from(pair[0].as_str()).style(theme::title_style()),
                        Cell::from(pair[1].as_str()),
                    ])
                });
                let table = Table::new(rows, columns::PAIRS)
                    .block(Block::bordered().title(format!(" {from} ")));
                frame.render_widget(table, area);
                columns::find_links_in_rows(
                    &mut self.links,
                    frame.buffer_mut(),
                    inner,
                    &columns::PAIRS,
                    pairs.iter(),
                );
            }
            Widget::Log { from, .. } => {
                let value = data::resolve_from(from, &self.snapshot, selected);
                let lines = data::as_lines(&self.redacted(&value));
                let visible = area.height.saturating_sub(2) as usize;
                let tail = lines.iter().rev().take(visible).rev();
                let tail: Vec<_> = tail.map(|line| data::printable(line)).collect();
                frame.render_widget(
                    Paragraph::new(tail.join("\n")).block(
                        Block::bordered().title(format!(" {from} ({} lines) ", lines.len())),
                    ),
                    area,
                );
                let shown = tail.iter().map(AsRef::as_ref);
                self.links.find_lines(frame.buffer_mut(), inner, shown);
            }
            Widget::Markdown { from, content } => {
                let mut text = match (from, content) {
                    (Some(from), _) => {
                        let value = data::resolve_from(from, &self.snapshot, selected);
                        Markdown::from_value(&self.redacted(&value), &self.redact)
                    }
                    (None, content) => Markdown::new(content.as_deref().unwrap_or("")),
                };
                let block = Block::bordered();
                let lines = text.lines(inner.width as usize).to_vec();
                let shown = 0..lines.len();
                frame.render_widget(Paragraph::new(lines).block(block), area);
                text.find_links(shown, frame.buffer_mut(), inner, &mut self.links);
            }
            Widget::Text { from, content } => {
                let text = match (from, content) {
                    (Some(from), _) => data::as_lines(&self.redacted(&data::resolve_from(
                        from,
                        &self.snapshot,
                        selected,
                    )))
                    .join("\n"),
                    (None, Some(c)) => c.clone(),
                    _ => String::new(),
                };
                // Every line takes at least one row, and there can be many more.
                let lines = text.lines().take(usize::from(inner.height));
                let text = lines.collect::<Vec<_>>().join("\n");
                let text = data::printable(&text);
                frame.render_widget(
                    Paragraph::new(text.as_ref())
                        .wrap(Wrap { trim: false })
                        .block(Block::bordered()),
                    area,
                );
                self.links.find(frame.buffer_mut(), inner, &text);
            }
            Widget::Gauge { from, max, label } => {
                let value = data::resolve_from(from, &self.snapshot, selected);
                let n = data::as_number(&value).unwrap_or(0.0);
                let ratio = data::ratio(n, max.unwrap_or(100.0));
                frame.render_widget(
                    Gauge::default()
                        .ratio(ratio)
                        .label(
                            self.redact
                                .redact_str(&label.clone().unwrap_or_else(|| format!("{n:.1}"))),
                        )
                        .block(Block::bordered().title(format!(" {from} "))),
                    area,
                );
            }
            Widget::Tree { from } => {
                let value = data::resolve_from(from, &self.snapshot, selected);
                let mut lines = Vec::new();
                tree_lines(
                    &self.redacted(&value),
                    0,
                    VIEW_TREE,
                    &mut lines,
                    &self.redact,
                );
                let visible = area.height.saturating_sub(2) as usize;
                lines.truncate(visible.max(1));
                frame.render_widget(
                    Paragraph::new(lines.join("\n"))
                        .block(Block::bordered().title(format!(" {from} "))),
                    area,
                );
                let shown = lines.iter().map(String::as_str);
                self.links.find_lines(frame.buffer_mut(), inner, shown);
            }
            Widget::Status {
                assert,
                label,
                warn_only,
            } => {
                let snapshot: Value = Value::Object(
                    self.snapshot
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
                let verdict = match consolier_expr::jq_eval(assert, &snapshot) {
                    Ok(out) if matches!(out.first(), Some(v) if !v.is_null() && *v != Value::Bool(false)) => {
                        consolier_core::Verdict::Ok
                    }
                    Ok(_) if *warn_only => consolier_core::Verdict::Warn,
                    Ok(_) => consolier_core::Verdict::Fail,
                    Err(_) => consolier_core::Verdict::Error,
                };
                // The assert itself runs on the raw snapshot above; only
                // the badge text (label or the assert expression) is masked.
                let text = self.redact.redact_str(&format!(
                    "{verdict}  {}",
                    label.as_deref().unwrap_or(assert)
                ));
                frame.render_widget(
                    Paragraph::new(text)
                        .style(theme::verdict_style(verdict))
                        .centered()
                        .block(Block::bordered()),
                    area,
                );
            }
            Widget::Sparkline { from, .. } => {
                let series = self.history.get(from.as_str()).cloned().unwrap_or_default();
                let scaled: Vec<u64> = series.iter().map(|v| (v * 100.0).max(0.0) as u64).collect();
                let last = series.last().copied().unwrap_or(0.0);
                frame.render_widget(
                    ratatui::widgets::Sparkline::default()
                        .data(&scaled)
                        .style(ratatui::style::Style::default().fg(theme::accent()))
                        .block(Block::bordered().title(format!(" {from} ({last:.2}) "))),
                    area,
                );
            }
            Widget::Chart { from, .. } => {
                let series = self.history.get(from.as_str()).cloned().unwrap_or_default();
                let points: Vec<(f64, f64)> = series
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i as f64, *v))
                    .collect();
                let (bottom, top) = data::chart_range(&series);
                let last = series.last().copied().unwrap_or(0.0);
                let dataset = ratatui::widgets::Dataset::default()
                    .marker(ratatui::symbols::Marker::Braille)
                    .graph_type(ratatui::widgets::GraphType::Line)
                    .style(ratatui::style::Style::default().fg(theme::accent()))
                    .data(&points);
                let chart = ratatui::widgets::Chart::new(vec![dataset])
                    .x_axis(
                        ratatui::widgets::Axis::default()
                            .bounds([0.0, points.len().max(2) as f64 - 1.0]),
                    )
                    .y_axis(
                        ratatui::widgets::Axis::default()
                            .bounds([bottom, top])
                            .labels([format!("{bottom:.1}"), format!("{top:.1}")]),
                    )
                    .block(Block::bordered().title(format!(" {from} ({last:.2}) ")));
                frame.render_widget(chart, area);
            }
            Widget::Tabs { tabs } => {
                self.tab_count = tabs.len();
                let active = self.active_tab.min(tabs.len().saturating_sub(1));
                let [bar, body] =
                    Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
                let titles: Vec<String> = tabs.iter().map(|t| t.name.clone()).collect();
                frame.render_widget(
                    ratatui::widgets::Tabs::new(titles)
                        .select(active)
                        .highlight_style(theme::title_style()),
                    bar,
                );
                if let Some(tab) = tabs.get(active) {
                    let layout = tab.layout.clone();
                    self.render_node(&layout, frame, body, first_table);
                }
            }
        }
    }
}

fn size_constraint(size: Option<&str>) -> Constraint {
    match size {
        None => Constraint::Fill(1),
        Some(s) => match s.strip_suffix('%') {
            Some(pct) => Constraint::Percentage(pct.trim().parse().unwrap_or(50)),
            None => Constraint::Length(s.trim().parse().unwrap_or(3)),
        },
    }
}

/// What a table is sorted by: numbers by their value, and before any text.
enum SortKey<'a> {
    Number(f64),
    Text(&'a str),
}

impl<'a> SortKey<'a> {
    fn new(special: Option<f64>, text: &'a str) -> Self {
        let number = special.or_else(|| text.parse().ok());
        number.map_or(SortKey::Text(text), SortKey::Number)
    }

    fn cmp(&self, other: &SortKey) -> Ordering {
        match (self, other) {
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            (SortKey::Text(a), SortKey::Text(b)) => a.cmp(b),
            (SortKey::Number(_), SortKey::Text(_)) => Ordering::Less,
            (SortKey::Text(_), SortKey::Number(_)) => Ordering::Greater,
        }
    }
}
