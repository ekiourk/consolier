//! Resolving `from` bindings and shaping JSON for widgets.

use std::borrow::Cow;

use indexmap::IndexMap;
use ratatui::text::Span;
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

/// A finite number for gauges and charts, which may be given as text.
pub fn as_number(value: &Value) -> Option<f64> {
    let number: Option<f64> = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').parse().ok(),
        _ => None,
    };
    number.filter(|n| n.is_finite())
}

/// How full a gauge is, from 0 to 1. The gauge widget panics on NaN.
pub fn ratio(n: f64, max: f64) -> f64 {
    let ratio = n / max;
    if ratio.is_nan() {
        return 0.0;
    }
    ratio.clamp(0.0, 1.0)
}

/// The text as the terminal can show it. It leaves out what it cannot draw,
/// such as tabs, which would join the words around them.
pub fn printable(text: &str) -> Cow<'_, str> {
    let missing = |c: char| (c.is_control() && c != '\n') || c == '\u{200b}';
    if !text.contains(missing) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\t', "    ").replace(missing, " "))
}

/// How many columns of the terminal a text takes.
pub fn width(text: &str) -> usize {
    Span::raw(text).width()
}

/// Break a line into pieces that fit, at spaces where possible.
pub fn wrap(line: &str, width: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    let mut used = 0;
    for c in line.chars() {
        let wide = Span::raw(c.to_string()).width();
        if used + wide > width && !piece.is_empty() {
            // Carry the word that does not fit over to the next piece.
            let word = match piece.rfind(' ') {
                Some(space) if c != ' ' => piece.split_off(space + 1),
                _ => String::new(),
            };
            pieces.push(std::mem::replace(&mut piece, word));
            used = Span::raw(piece.as_str()).width();
        }
        piece.push(c);
        used += wide;
    }
    pieces.push(piece);
    pieces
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

/// The lowest and highest value on a chart's axis, with some space around the
/// line. It goes below zero only if a value does.
pub fn chart_range(series: &[f64]) -> (f64, f64) {
    let Some(low) = series.iter().copied().reduce(f64::min) else {
        return (0.0, 1.0);
    };
    let high = series.iter().copied().fold(low, f64::max);
    let space = ((high - low) * 0.1).max(0.1);
    let bottom = if low < 0.0 {
        low - space
    } else {
        (low - space).max(0.0)
    };
    (bottom, high + space)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn line_is_wrapped_at_spaces() {
        assert_eq!(wrap("one two three", 8), ["one two ", "three"]);
    }

    #[test]
    fn word_longer_than_the_width_is_broken() {
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
    }

    #[test]
    fn wide_characters_are_counted_by_their_width() {
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
    }

    #[test]
    fn nan_is_not_a_number() {
        assert_eq!(as_number(&json!("NaN")), None);
    }

    #[test]
    fn gauge_without_a_range_is_empty() {
        // 0 / 0 is NaN, which the gauge widget panics on.
        assert_eq!(ratio(0.0, 0.0), 0.0);
    }

    #[test]
    fn chart_has_space_around_its_line() {
        assert_eq!(chart_range(&[200.0, 100.0, 150.0]), (90.0, 210.0));
    }

    #[test]
    fn chart_of_counts_does_not_go_below_zero() {
        // A tenth of the distance would be 240 below the lowest value.
        assert_eq!(chart_range(&[2406.0, 6.0]), (0.0, 2646.0));
        assert_eq!(chart_range(&[0.0]), (0.0, 0.1));
    }

    #[test]
    fn chart_with_negative_values_has_space_below_them() {
        assert_eq!(chart_range(&[-10.0, 10.0]), (-12.0, 12.0));
    }

    #[test]
    fn chart_without_values_has_a_range() {
        let (low, high) = chart_range(&[]);
        assert!(low < high);
    }
}
