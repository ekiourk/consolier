//! Resolving `from` bindings and shaping JSON for widgets.

use indexmap::IndexMap;
use serde_json::Value;

/// Resolve a `from` expression (`source [| jq]`) against a snapshot.
/// `selected` is bound as `$selected` in the jq half.
pub fn resolve_from(from: &str, snapshot: &IndexMap<String, Value>, selected: usize) -> Value {
    let (name, tail) = match from.split_once('|') {
        Some((n, t)) => (n.trim(), Some(t)),
        None => (from.trim(), None),
    };
    let Some(base) = snapshot.get(name) else {
        return Value::Null;
    };
    match tail {
        None => base.clone(),
        Some(tail) => {
            // `?` swallows runtime errors: absent/null-shaped data renders as
            // empty. (A FAILED source never reaches jq — the view shows its
            // error panel instead; compile errors are caught by `validate`.)
            let program = format!("{selected} as $selected | (({tail}))?");
            match consolier_expr::jq_eval(&program, base) {
                Ok(mut out) if out.len() == 1 => out.remove(0),
                Ok(out) if out.is_empty() => Value::Null,
                Ok(out) => Value::Array(out),
                Err(e) => Value::String(format!("jq error: {e}")),
            }
        }
    }
}

/// An array of objects -> (columns, rows-of-strings, raw rows).
pub fn table_rows(
    value: &Value,
    columns: &[String],
) -> (Vec<String>, Vec<Vec<String>>, Vec<Value>) {
    let items: Vec<Value> = match value {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        other => vec![other.clone()],
    };
    let columns: Vec<String> = if columns.is_empty() {
        match items.first() {
            Some(Value::Object(m)) => m.keys().take(8).cloned().collect(),
            _ => vec!["value".into()],
        }
    } else {
        columns.to_vec()
    };
    let rows = items
        .iter()
        .map(|item| {
            columns
                .iter()
                .map(|c| {
                    cell(
                        item.get(c)
                            .unwrap_or(if item.is_object() { &Value::Null } else { item }),
                    )
                })
                .collect()
        })
        .collect();
    (columns, rows, items)
}

pub fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Anything -> displayable lines (for log/text widgets).
pub fn as_lines(value: &Value) -> Vec<String> {
    match value {
        Value::Null => vec![],
        Value::String(s) => s.lines().map(String::from).collect(),
        Value::Array(items) => items
            .iter()
            .flat_map(|i| match i {
                Value::String(s) => s.lines().map(String::from).collect::<Vec<_>>(),
                other => vec![other.to_string()],
            })
            .collect(),
        Value::Object(m) => {
            // Prefer raw command output when the value is an exec result.
            if let Some(Value::String(s)) = m.get("stdout") {
                let mut lines: Vec<String> = s.lines().map(String::from).collect();
                if let Some(Value::String(e)) = m.get("stderr")
                    && !e.trim().is_empty()
                {
                    lines.extend(e.lines().map(String::from));
                }
                return lines;
            }
            serde_json::to_string_pretty(value)
                .unwrap_or_default()
                .lines()
                .map(String::from)
                .collect()
        }
        other => vec![other.to_string()],
    }
}

/// An object -> key/value pairs.
pub fn as_pairs(value: &Value) -> Vec<(String, String)> {
    match value {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), cell(v))).collect(),
        Value::Null => vec![],
        other => vec![("value".into(), cell(other))],
    }
}

/// A number for gauges: plain number, or a numeric field of an exec result.
pub fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').parse().ok(),
        _ => None,
    }
}

/// The error of a failed source result, if it is one.
pub fn source_error(value: &Value) -> Option<String> {
    if value.get("success") == Some(&Value::Bool(false)) {
        Some(
            value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("source call failed")
                .to_string(),
        )
    } else {
        None
    }
}
