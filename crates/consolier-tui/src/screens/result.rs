//! How the result of a finished step is shown: by its shape.

use consolier_core::{Redactor, StepReport};
use indexmap::IndexMap;
use ratatui::widgets::TableState;
use serde_json::Value;

use super::output::{Body, Panel, TableBody};
use crate::data;

const MAX_ROWS: usize = 5000;
const MAX_LINES: usize = 20_000;
/// Nested objects with up to this many simple fields get a column for each.
const MAX_SPREAD: usize = 3;
/// A longer cell does not push other columns out of the pane.
const MAX_CELL: usize = 30;

/// The panel for a step's result; `None` if only its raw output makes sense.
/// `kind` is the connector, `printed` what has arrived of what the step printed.
pub fn panel(
    name: &str,
    kind: Option<&str>,
    report: &StepReport,
    printed: &[&str],
    redact: &Redactor,
) -> Option<Panel> {
    let result = &report.result;
    let mut facts = Vec::new();
    let stdout = match kind {
        Some("exec" | "kubernetes") => result["stdout"].as_str().unwrap_or(""),
        _ => "",
    };
    // Lines may arrive after the result, so they do not tell on their own.
    let body = if !printed.is_empty() || !stdout.trim().is_empty() {
        let is_json = result["json"].is_object() || result["json"].is_array();
        // `printed` also has error messages and what earlier attempts printed.
        if !is_json || !printed.iter().copied().eq(stdout.lines()) {
            return None;
        }
        by_shape(&result["json"], &mut facts, redact)
    } else {
        match kind {
            _ if result.is_null() => return None,
            Some("http") if result["status"].is_u64() => {
                facts.push(format!("HTTP {}", result["status"]));
                if let Some(ms) = result["duration_ms"].as_u64() {
                    facts.push(format!("{ms}ms"));
                }
                match (&result["json"], result["text"].as_str()) {
                    (Value::Null, None | Some("")) => Body::Message("the body is empty".into()),
                    (Value::Null, Some(text)) => prose(text, redact),
                    (json, _) => by_shape(json, &mut facts, redact),
                }
            }
            Some("sql") if result["success"] == true && result["rows"].is_array() => {
                by_shape(&result["rows"], &mut facts, redact)
            }
            Some("kubernetes") if result["items"].is_array() => {
                kubernetes_list(&result["items"], redact)
            }
            Some("grpc") if result["response"].is_object() => {
                by_shape(&result["response"], &mut facts, redact)
            }
            _ => by_shape(result, &mut facts, redact),
        }
    };
    Some(Panel {
        title: format!("{name}: result"),
        facts: facts.join(" · "),
        body,
    })
}

/// Simple values that stand next to a list go to `facts`.
fn by_shape(value: &Value, facts: &mut Vec<String>, redact: &Redactor) -> Body {
    match value {
        Value::Array(items) if items.is_empty() => Body::Message("no rows".into()),
        Value::Array(items) if is_list_of_objects(value) => {
            table(items, spread, redact).unwrap_or_else(|| Body::tree(value, redact))
        }
        Value::Object(fields) if fields.is_empty() => Body::Message("the result is empty".into()),
        Value::Object(fields) => {
            let (lists, others): (Vec<_>, Vec<_>) =
                fields.iter().partition(|(_, v)| is_list_of_objects(v));
            let simple = others.iter().all(|(_, v)| is_simple(v));
            match lists[..] {
                [] if simple => Body::pairs(
                    fields
                        .iter()
                        .map(|(k, v)| vec![redact.redact_str(k), text_of(v, redact)])
                        .collect(),
                ),
                [(_, Value::Array(items))] if simple => match table(items, spread, redact) {
                    Some(table) => {
                        let others = others.iter();
                        facts.extend(others.map(|(k, v)| {
                            format!("{}: {}", redact.redact_str(k), text_of(v, redact))
                        }));
                        table
                    }
                    None => Body::tree(value, redact),
                },
                _ => Body::tree(value, redact),
            }
        }
        Value::Array(_) => Body::tree(value, redact),
        simple => prose(&data::cell(simple), redact),
    }
}

fn is_list_of_objects(value: &Value) -> bool {
    let items = value.as_array();
    items.is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_object))
}

/// Whether a value reads well on one line.
fn is_simple(value: &Value) -> bool {
    let nested = |v: &Value| v.is_object() || v.is_array();
    match value {
        Value::Array(items) => !items.iter().any(nested),
        other => !nested(other),
    }
}

/// A value on one line.
fn text_of(value: &Value, redact: &Redactor) -> String {
    let text = match value {
        Value::Array(items) if !items.is_empty() && is_simple(value) => {
            let items: Vec<String> = items.iter().map(data::cell).collect();
            items.join(", ")
        }
        other => data::cell(other),
    };
    redact.redact_str(&text).replace(char::is_control, " ")
}

fn prose(text: &str, redact: &Redactor) -> Body {
    let lines = redact.redact_str(text).replace('\t', "    ");
    let mut shown: Vec<String> = lines.lines().take(MAX_LINES).map(String::from).collect();
    if lines.lines().nth(MAX_LINES).is_some() {
        shown.push("… (the rest is left out)".into());
    }
    Body::prose(shown)
}

/// The rank (lowest first), column name and value of each field of a row.
type Fields<'a> = Vec<(u8, String, &'a Value)>;

/// `fields` gives the columns of a row. `None` if no column holds simple values.
fn table(items: &[Value], fields: fn(&Value) -> Fields, redact: &Redactor) -> Option<Body> {
    /// What the rows have in one column.
    #[derive(Default)]
    struct Column {
        cells: Vec<(usize, String)>,
        nested: bool,
        rank: u8,
        filled: bool,
    }
    let mut columns: IndexMap<String, Column> = IndexMap::new();
    for (row, item) in items.iter().take(MAX_ROWS).enumerate() {
        for (rank, name, value) in fields(item) {
            let column = columns.entry(name).or_default();
            column.nested |= !is_simple(value);
            column.rank = rank;
            column.filled |= !value.is_null();
            column.cells.push((row, text_of(value, redact)));
        }
    }
    // `status` may be null in one row and spread to `status.value` in others.
    let names: Vec<String> = columns.keys().cloned().collect();
    columns.retain(|name, column| {
        let prefix = format!("{name}.");
        column.filled || !names.iter().any(|other| other.starts_with(&prefix))
    });
    if columns.values().all(|column| column.nested) {
        return None;
    }
    // What does not fit is left out, so the most telling columns come first.
    // A stable sort: columns of the same rank keep their order.
    columns.sort_by_key(|_, column| (column.nested, column.rank));

    let mut rows = vec![Vec::new(); items.len().min(MAX_ROWS)];
    let mut names = Vec::new();
    let mut widths = Vec::new();
    for (i, (name, column)) in columns.into_iter().enumerate() {
        let name = redact.redact_str(&name).replace(char::is_control, " ");
        let mut width = data::width(&name);
        for (row, cell) in column.cells {
            width = width.max(data::width(&cell));
            // Rows without the columns before this one get empty cells.
            rows[row].resize(i, String::new());
            rows[row].push(cell);
        }
        names.push(name);
        widths.push(width.clamp(1, MAX_CELL) as u16);
    }
    Some(Body::Table(TableBody {
        all_columns: names.len(),
        columns: names,
        widths,
        all_rows: items.len(),
        note: None,
        rows,
        state: TableState::default().with_selected(0),
    }))
}

/// The fields of a row; those of small nested objects as `outer.inner`.
fn spread(row: &Value) -> Fields<'_> {
    let mut fields = Vec::new();
    for (name, value) in row.as_object().into_iter().flatten() {
        match value {
            Value::Object(inner)
                if (1..=MAX_SPREAD).contains(&inner.len())
                    && inner.values().all(is_simple)
                    && !inner
                        .keys()
                        .any(|k| row.get(format!("{name}.{k}")).is_some()) =>
            {
                fields.extend(inner.iter().map(|(k, v)| (3, format!("{name}.{k}"), v)));
            }
            _ => {
                let rank = match name.as_str() {
                    "id" => 0,
                    "name" => 1,
                    _ => 2,
                };
                fields.push((rank, name.clone(), value));
            }
        }
    }
    fields
}

fn kubernetes_list(items: &Value, redact: &Redactor) -> Body {
    match items.as_array().filter(|items| !items.is_empty()) {
        Some(rows) => match table(rows, kubernetes_fields, redact) {
            Some(Body::Table(table)) => Body::Table(TableBody {
                note: Some("main fields only"),
                ..table
            }),
            _ => Body::tree(items, redact),
        },
        None => Body::Message("no rows".into()),
    }
}

/// Objects have too many fields for a table; these tell them apart.
fn kubernetes_fields(object: &Value) -> Fields<'_> {
    let columns = [
        ("name", "/metadata/name"),
        ("namespace", "/metadata/namespace"),
        ("status", "/status/phase"),
        ("created", "/metadata/creationTimestamp"),
    ];
    let found = columns.map(|(name, path)| Some((0, name.to_string(), object.pointer(path)?)));
    found.into_iter().flatten().collect()
}
