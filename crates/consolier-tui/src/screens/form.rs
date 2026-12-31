use consolier_core::Redactor;
use consolier_spec::{ParamType, Procedure};
use indexmap::IndexMap;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::{Block, Cell, Paragraph, Row, Table, TableState, Wrap};
use serde_json::Value;

use super::columns;
use super::keys::{self, Key};
use crate::app::Nav;
use crate::data;
use crate::links::Links;
use crate::theme;

/// Live options for a `choices_from` param.
enum ChoiceLoad {
    /// No `choices_from` declared; `spec.choices` (possibly empty) applies.
    Static,
    Loading,
    Ready(Vec<String>),
    Failed(String),
}

struct Field {
    spec: consolier_spec::Param,
    choices: ChoiceLoad,
    /// Everything edits as text; coerced on submit.
    text: String,
    error: Option<String>,
}

impl Field {
    fn name(&self) -> &str {
        &self.spec.name
    }
    fn kind(&self) -> ParamType {
        self.spec.kind
    }
    /// The list that cycling and validation use right now.
    fn effective_choices(&self) -> &[String] {
        match &self.choices {
            ChoiceLoad::Ready(list) => list,
            _ => &self.spec.choices,
        }
    }
}

pub struct FormScreen {
    procedure: Procedure,
    fields: Vec<Field>,
    state: TableState,
    error: Option<String>,
    /// Display-only masking: field values stay raw for submission, but a
    /// choice whose value is a known secret is shown masked.
    redact: Redactor,
    /// Ask before running, even if the procedure is not destructive.
    confirm: bool,
    /// Those of the last drawing.
    pub links: Links,
}

/// The columns for names, values and errors.
const COLUMNS: [Constraint; 3] = [
    Constraint::Percentage(25),
    Constraint::Fill(1),
    Constraint::Percentage(20),
];

impl FormScreen {
    pub fn new(
        procedure: Procedure,
        prefill: &IndexMap<String, String>,
        redact: &Redactor,
        confirm: bool,
    ) -> Self {
        let fields = procedure
            .params
            .iter()
            .map(|p| {
                let text = prefill
                    .get(&p.name)
                    .cloned()
                    .or_else(|| p.default.as_ref().map(default_text))
                    .unwrap_or_default();
                Field {
                    choices: if p.choices_from.is_some() {
                        ChoiceLoad::Loading
                    } else {
                        ChoiceLoad::Static
                    },
                    spec: p.clone(),
                    text,
                    error: None,
                }
            })
            .collect();
        let mut state = TableState::default();
        state.select(Some(0));
        FormScreen {
            procedure,
            fields,
            state,
            error: None,
            redact: redact.clone(),
            confirm,
            links: Links::default(),
        }
    }

    fn selected(&self) -> usize {
        self.state.selected().unwrap_or(0)
    }

    pub fn procedure_name(&self) -> &str {
        &self.procedure.name
    }

    pub fn set_choices(&mut self, param: &str, outcome: Result<Vec<String>, String>) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.spec.name == param) {
            f.choices = match outcome {
                Ok(list) => ChoiceLoad::Ready(list),
                Err(e) => ChoiceLoad::Failed(e),
            };
            // An empty text field adopts the first option so enter just works.
            if f.text.is_empty()
                && let ChoiceLoad::Ready(list) = &f.choices
                && let Some(first) = list.first()
            {
                f.text = first.clone();
            }
        }
    }

    fn submit(&mut self) -> Option<Value> {
        let mut out = serde_json::Map::new();
        let mut ok = true;
        for f in &mut self.fields {
            f.error = None;
            match coerce(f) {
                Ok(Value::Null) if f.spec.required => {
                    f.error = Some("required".into());
                    ok = false;
                }
                Ok(v) => {
                    out.insert(f.spec.name.clone(), v);
                }
                Err(e) => {
                    f.error = Some(e);
                    ok = false;
                }
            }
        }
        ok.then_some(Value::Object(out))
    }

    pub fn keys(&self) -> Vec<Key> {
        let mut keys = vec![
            Key::new(
                "",
                "type into the highlighted field",
                "Type to fill in the highlighted field, backspace to delete",
            ),
            Key::new("↑ ↓ tab shift+tab", "↑↓ switch", "Go to another field"),
        ];
        if let Some(field) = self.fields.get(self.selected()) {
            if field.kind() == ParamType::Bool {
                keys.push(Key::new("← → space", "", "Switch between true and false"));
            } else if !field.effective_choices().is_empty() {
                keys.push(Key::new("← →", "", "Go through the choices of this field"));
            }
        }
        keys.push(Key::new("enter", "enter run", "Run the procedure"));
        keys.push(Key::new("esc", "esc back", "Go back without running it"));
        keys
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        let i = self.selected();
        match key.code {
            KeyCode::Esc => return Nav::Back,
            KeyCode::Down | KeyCode::Tab => {
                self.state
                    .select(Some((i + 1).min(self.fields.len().saturating_sub(1))));
            }
            KeyCode::Up | KeyCode::BackTab => {
                self.state.select(Some(i.saturating_sub(1)));
            }
            KeyCode::Enter => {
                if let Some(params) = self.submit() {
                    return Nav::Run {
                        procedure: self.procedure.name.clone(),
                        params,
                        confirm: self.confirm,
                    };
                }
                self.error = Some("fill the required fields first (just type)".into());
            }
            KeyCode::Left | KeyCode::Right => {
                if let Some(f) = self.fields.get_mut(i) {
                    match f.kind() {
                        ParamType::Bool => f.text = toggle_bool(&f.text),
                        _ if !f.effective_choices().is_empty() => {
                            let choices = f.effective_choices();
                            let cur = choices.iter().position(|c| *c == f.text).unwrap_or(0);
                            let next = if key.code == KeyCode::Right {
                                (cur + 1) % choices.len()
                            } else {
                                (cur + choices.len() - 1) % choices.len()
                            };
                            f.text = choices[next].clone();
                        }
                        _ => {}
                    }
                }
            }
            KeyCode::Backspace => {
                if let Some(f) = self.fields.get_mut(i) {
                    f.text.pop();
                }
            }
            KeyCode::Char(' ') => {
                if let Some(f) = self.fields.get_mut(i) {
                    match f.kind() {
                        ParamType::Bool => f.text = toggle_bool(&f.text),
                        _ => f.text.push(' '),
                    }
                }
            }
            KeyCode::Char(c) => {
                if let Some(f) = self.fields.get_mut(i) {
                    f.text.push(c);
                }
            }
            _ => {}
        }
        Nav::None
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, doc, bar] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(4),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        let selected_index = self.selected();
        let texts: Vec<Vec<String>> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let label = format!("{}{}", f.name(), if f.spec.required { " *" } else { "" });
                let hint = match (&f.choices, f.kind()) {
                    (_, ParamType::Bool) => " (←/→ toggles)".to_string(),
                    (ChoiceLoad::Loading, _) => " (choices: loading…)".to_string(),
                    (ChoiceLoad::Failed(e), _) => {
                        let short: String = e.chars().take(40).collect();
                        format!(" (choices unavailable: {short} — type freely)")
                    }
                    (ChoiceLoad::Ready(list), _) => format!(" (←/→ {} options)", list.len()),
                    (ChoiceLoad::Static, ParamType::Choice) => " (←/→ cycles)".to_string(),
                    (ChoiceLoad::Static, ParamType::Multichoice) => {
                        " (comma-separated)".to_string()
                    }
                    _ => String::new(),
                };
                // A visible cursor on the focused field: the form edits by
                // simply typing, and the screen must say so.
                let cursor = if i == selected_index { "▌" } else { "" };
                let value = format!("{}{cursor}{}", mask(f, &self.redact), hint);
                let error_text = self
                    .redact
                    .redact_str(f.error.as_deref().unwrap_or_default());
                let texts = [label, value, error_text];
                texts.map(|t| data::printable(&t).into_owned()).to_vec()
            })
            .collect();
        let rows = self.fields.iter().zip(&texts).map(|(f, texts)| {
            let row = Row::new([
                Cell::from(texts[0].as_str()).style(theme::title_style()),
                Cell::from(texts[1].as_str()),
                Cell::from(texts[2].as_str()).style(theme::token_style("fail")),
            ]);
            match f.error {
                Some(_) => row.style(theme::token_style("fail")),
                None => row,
            }
        });
        let count = self.fields.len();
        let table = Table::new(rows, COLUMNS)
            .row_highlight_style(theme::selected_style())
            .block(Block::bordered().title(format!(
                " {} — {} param(s){} ",
                self.procedure.name,
                count,
                if self.procedure.destructive {
                    "  ⚠ destructive"
                } else {
                    ""
                }
            )));
        frame.render_stateful_widget(table, main, &mut self.state);
        self.links = Links::default();
        let inner = Block::bordered().inner(main);
        let shown = texts.iter().skip(self.state.offset());
        columns::find_links_in_rows(&mut self.links, frame.buffer_mut(), inner, &COLUMNS, shown);

        let (doc_text, generated) = match self
            .fields
            .get(self.selected())
            .and_then(|f| f.spec.doc.clone())
            .or_else(|| self.procedure.doc.clone())
        {
            Some(d) => (d, false),
            None => (
                self.fields
                    .get(self.selected())
                    .map(|f| synthesized_doc(&f.spec))
                    .unwrap_or_default(),
                true,
            ),
        };
        // The synthesized doc quotes defaults/choices from the spec;
        // mask known secrets in what is generated, leave authored docs be.
        let doc_text = if generated {
            self.redact.redact_str(&doc_text)
        } else {
            doc_text
        };
        frame.render_widget(
            Paragraph::new(data::printable(&doc_text))
                .wrap(Wrap { trim: false })
                .block(Block::bordered()),
            doc,
        );
        let mut keys = self.keys();
        if let Some(e) = &self.error {
            // First, where a narrow terminal shows it too.
            keys.insert(0, Key::new("", &format!("✗ {e}"), ""));
        }
        super::hint_bar(frame, bar, &keys::bar("F1", &keys));
    }
}

fn mask(f: &Field, redact: &Redactor) -> String {
    if matches!(f.kind(), ParamType::Secret) {
        "•".repeat(f.text.len())
    } else {
        // Display only: a choice whose raw value is a known secret stays
        // submittable (it lives raw in `text`) but is shown masked.
        redact.redact_str(&f.text)
    }
}

fn toggle_bool(s: &str) -> String {
    if s == "true" {
        "false".into()
    } else {
        "true".into()
    }
}

fn default_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|i| match i {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}

fn coerce(f: &Field) -> Result<Value, String> {
    let raw = f.text.trim();
    if raw.is_empty() {
        return Ok(Value::Null);
    }
    match f.kind() {
        ParamType::String | ParamType::Secret | ParamType::Path | ParamType::Duration => {
            f.spec.check_pattern(raw)?;
            Ok(Value::String(raw.into()))
        }
        ParamType::Int => raw
            .parse::<i64>()
            .map(Value::from)
            .map_err(|e| e.to_string()),
        ParamType::Float => raw
            .parse::<f64>()
            .map(Value::from)
            .map_err(|e| e.to_string()),
        ParamType::Bool => raw
            .parse::<bool>()
            .map(Value::from)
            .map_err(|e| e.to_string()),
        ParamType::Choice => {
            let choices = f.effective_choices();
            if choices.is_empty() || choices.iter().any(|c| c == raw) {
                Ok(Value::String(raw.into()))
            } else {
                Err(format!("not one of the {} known options", choices.len()))
            }
        }
        ParamType::Multichoice => {
            let items: Vec<&str> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let choices = f.effective_choices();
            for i in &items {
                if !choices.is_empty() && !choices.iter().any(|c| c == i) {
                    return Err(format!("{i:?} is not a known option"));
                }
                f.spec.check_pattern(i)?;
            }
            Ok(Value::from(items))
        }
    }
}

/// When the deck says nothing, say what the spec knows.
fn synthesized_doc(p: &consolier_spec::Param) -> String {
    let mut parts = vec![format!("{}: {:?}", p.name, p.kind).to_lowercase()];
    if p.required {
        parts.push("required".into());
    }
    if let Some(d) = &p.default {
        parts.push(format!("default {d}"));
    }
    if let Some(pat) = &p.pattern {
        parts.push(format!("must match {pat}"));
    }
    if p.choices_from.is_some() {
        parts.push("options are fetched live".into());
    } else if !p.choices.is_empty() {
        parts.push(format!("one of {:?}", p.choices));
    }
    format!(
        "{}\n(no description in the deck — add `doc:` to this param)",
        parts.join(", ")
    )
}
