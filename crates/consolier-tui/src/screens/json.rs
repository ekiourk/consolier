//! Colors for JSON shown as text.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme;

/// One line of JSON with its parts colored. What is not JSON stays plain:
/// masking may have replaced part of it.
pub fn colored(line: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '+' | '.');
        let (len, style) = if first == '"' {
            let len = text_len(rest);
            let is_name = rest[len..].trim_start().starts_with(':');
            (
                len,
                if is_name {
                    theme::json_name()
                } else {
                    theme::json_text()
                },
            )
        } else if word(first) {
            let len = rest.find(|c| !word(c)).unwrap_or(rest.len());
            let style = match &rest[..len] {
                "true" | "false" | "null" => theme::json_word(),
                number if number.parse::<f64>().is_ok() => theme::json_number(),
                _ => Style::default(),
            };
            (len, style)
        } else {
            let len = rest.find(|c| c == '"' || word(c)).unwrap_or(rest.len());
            (len, Style::default())
        };
        spans.push(Span::styled(rest[..len].to_string(), style));
        rest = &rest[len..];
    }
    Line::from(spans)
}

/// The length of the quoted text at the start, with its quotes.
fn text_len(quoted: &str) -> usize {
    let mut escaped = false;
    for (i, c) in quoted.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return i + 1,
            _ => {}
        }
    }
    quoted.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    /// The colored parts of a line.
    fn parts(line: &str) -> Vec<(String, Color)> {
        let spans = colored(line).spans.into_iter();
        let colors = spans.filter_map(|s| Some((s.content.to_string(), s.style.fg?)));
        colors.collect()
    }

    fn text(line: &str) -> String {
        colored(line)
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect()
    }

    #[test]
    fn names_differ_from_text() {
        let wanted = [
            ("\"a\"".into(), Color::Cyan),
            ("\"b\"".into(), Color::Green),
        ];
        assert_eq!(parts(r#"  "a": "b","#), wanted);
    }

    #[test]
    fn numbers_and_words_have_colors() {
        let wanted = [
            ("-1.5e3".into(), Color::Magenta),
            ("true".into(), Color::Blue),
            ("null".into(), Color::Blue),
        ];
        assert_eq!(parts("[-1.5e3,true,null]"), wanted);
    }

    #[test]
    fn escaped_quote_does_not_end_a_text() {
        let line = r#""a \" b\\""#;
        assert_eq!(parts(line), [(line.into(), Color::Green)]);
    }

    #[test]
    fn no_character_is_lost() {
        // A masked secret can leave something that is not JSON.
        for line in [r#"{"a": •••, "b": tru, "é\"#, "", "}", r#""open"#] {
            assert_eq!(text(line), line);
        }
    }
}
