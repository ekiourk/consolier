//! A tree whose branches can be folded.

use consolier_core::Redactor;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, List, ListItem, ListState};
use serde_json::Value;

use super::output::select;
use super::run::Scroll;
use crate::data;
use crate::links::Links;
use crate::theme;

const MAX_LINES: usize = 20_000;
/// More than parsed JSON can have.
const MAX_DEPTH: usize = 200;
/// A tree with more lines starts with only two levels open.
const LARGE: usize = 100;

struct Node {
    depth: usize,
    text: String,
    /// How many branches and values are right below; 0 for a value.
    children: usize,
    open: bool,
}

pub struct Tree {
    /// Every line, also those inside folded branches.
    nodes: Vec<Node>,
    /// The selected one of the visible lines.
    state: ListState,
}

impl Tree {
    /// Values are already masked; `redact` is for object keys.
    pub fn new(value: &Value, redact: &Redactor) -> Self {
        let mut nodes = Vec::new();
        add(value, 0, &mut nodes, redact);
        if nodes.len() > MAX_LINES {
            nodes.truncate(MAX_LINES);
            nodes.push(Node {
                depth: 0,
                text: "… (the rest is left out)".into(),
                children: 0,
                open: false,
            });
        }
        if nodes.len() > LARGE {
            for node in nodes.iter_mut().filter(|node| node.depth > 0) {
                node.open = false;
            }
        }
        Tree {
            nodes,
            state: ListState::default().with_selected(Some(0)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Positions in `nodes` of the lines that are not inside a folded branch.
    fn visible(&self) -> Vec<usize> {
        let mut folded = None;
        let mut visible = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if folded.is_some_and(|depth| node.depth > depth) {
                continue;
            }
            folded = (node.children > 0 && !node.open).then_some(node.depth);
            visible.push(i);
        }
        visible
    }

    /// Fold or unfold the selected branch.
    pub fn toggle(&mut self) {
        let selected = self.state.selected().unwrap_or(0);
        if let Some(i) = self.visible().get(selected) {
            let node = &mut self.nodes[*i];
            node.open = !node.open;
        }
    }

    pub fn scroll(&mut self, scroll: impl FnOnce(&mut Scroll, usize)) {
        let selected = select(self.state.selected(), self.visible().len(), scroll);
        self.state.select(Some(selected));
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, block: Block, links: &mut Links) {
        let inner = block.inner(area);
        let items = self.visible().into_iter().map(|i| {
            let Node {
                depth,
                text,
                children,
                open,
            } = &self.nodes[i];
            let pad = "  ".repeat(*depth);
            ListItem::new(match (children, open) {
                (0, _) => format!("{pad}{text}"),
                (_, true) => format!("{pad}▾ {text}"),
                (_, false) => format!("{pad}▸ {text} ({children})"),
            })
        });
        let list = List::new(items)
            .block(block)
            .highlight_style(theme::selected_style());
        frame.render_stateful_widget(list, area, &mut self.state);
        let shown = self.visible().into_iter().skip(self.state.offset());
        let texts = shown.map(|i| self.nodes[i].text.as_str());
        links.find_lines(frame.buffer_mut(), inner, texts);
    }
}

fn add(value: &Value, depth: usize, out: &mut Vec<Node>, redact: &Redactor) {
    let children: Vec<(Option<String>, &Value)> = match value {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| (Some(redact.redact_str(k)), v))
            .collect(),
        Value::Array(items) => {
            let items = items.iter().enumerate();
            items.map(|(i, v)| (Some(format!("[{i}]")), v)).collect()
        }
        _ => vec![(None, value)],
    };
    for (name, value) in children {
        if depth > MAX_DEPTH || out.len() > MAX_LINES {
            return;
        }
        let below = match value {
            Value::Object(map) => map.len(),
            Value::Array(items) => items.len(),
            _ => 0,
        };
        let text = match name {
            Some(name) if below > 0 => name,
            Some(name) => format!("{name}: {}", data::cell(value)),
            None => data::cell(value),
        };
        out.push(Node {
            depth,
            text: text.replace(char::is_control, " "),
            children: below,
            open: true,
        });
        if below > 0 {
            add(value, depth + 1, out, redact);
        }
    }
}
