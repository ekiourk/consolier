//! Markdown drawn in the terminal: the help pages and the `markdown` widget.
//!
//! A text is parsed ONCE into styled lines, wrapped to the width of the pane,
//! and the viewport scrolls over the result. Styling state (code fences, table
//! blocks) must never be computed from the visible window: whatever opened a
//! block may have scrolled away.

use consolier_core::Redactor;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::data;
use crate::theme;

#[derive(Default)]
pub struct Markdown {
    items: Vec<Item>,
    /// `items` wrapped to `width`.
    wrapped: Vec<Line<'static>>,
    width: Option<usize>,
}

impl Markdown {
    pub fn new(text: &str) -> Self {
        Markdown {
            items: parse_page(text),
            ..Markdown::default()
        }
    }

    /// For a value from a step or source. Data is shown as it is: its lines
    /// are not a paragraph.
    pub fn from_value(value: &Value, redact: &Redactor) -> Self {
        let is_data = match value {
            Value::Object(fields) => !fields.get("stdout").is_some_and(Value::is_string),
            Value::Array(items) => items.iter().any(|item| item.is_object() || item.is_array()),
            _ => false,
        };
        // Masked before markup is taken out, as object keys are not yet.
        let text = redact.redact_str(&data::as_lines(value).join("\n"));
        match is_data {
            true => Markdown::new(&format!("```\n{text}")),
            false => Markdown::new(&text),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn lines(&mut self, width: usize) -> &[Line<'static>] {
        if self.width != Some(width) {
            self.wrapped = wrap_page(&self.items, width);
            self.width = Some(width);
        }
        &self.wrapped
    }

    /// How many lines there were when last drawn.
    pub fn len(&self) -> usize {
        self.wrapped.len()
    }
}

/// A line before wrapping: a heading, a whole paragraph or bullet, a table
/// row or a line of code.
pub struct Item {
    pub line: Line<'static>,
    /// Where wrapped lines start; `None` keeps the line as it is (code).
    pub indent: Option<usize>,
}

/// Parse one whole Markdown page. The lines of a paragraph or bullet become
/// one item, so that they can be wrapped to any width.
pub fn parse_page(text: &str) -> Vec<Item> {
    let mut out = Vec::new();
    let mut in_code = false;
    // Where the list items around the current line start.
    let mut levels: Vec<usize> = Vec::new();
    // The terminal does not draw tabs.
    let text = text.replace('\t', "    ");
    let mut lines = text.lines().peekable();
    while let Some(raw) = lines.next() {
        if raw.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push(Item {
                line: Line::styled(format!("  {raw}"), theme::token_style("accent")),
                indent: None,
            });
            continue;
        }
        if raw.trim_start().starts_with('|') {
            let mut block = vec![raw];
            while lines
                .peek()
                .is_some_and(|n| n.trim_start().starts_with('|'))
            {
                block.push(lines.next().expect("peeked"));
            }
            render_table(&block, &mut out);
            continue;
        }
        if let Some((level, title)) = heading(raw) {
            levels.clear();
            let style = match level {
                1 => theme::title_style().add_modifier(Modifier::UNDERLINED),
                2 => theme::title_style(),
                _ => Style::default().add_modifier(Modifier::BOLD),
            };
            out.push(Item {
                line: Line::from(inline_spans(title)).style(style),
                indent: Some(0),
            });
            continue;
        }
        let marker = list_marker(raw);
        let (prefix, first) = match &marker {
            Some((marker, text)) => {
                // As deep as there are open items that start further left.
                let column = raw.len() - raw.trim_start().len();
                levels.retain(|level| *level < column);
                levels.push(column);
                (format!("{}{marker} ", "  ".repeat(levels.len())), *text)
            }
            None => {
                if !raw.starts_with(' ') && !raw.is_empty() {
                    levels.clear();
                }
                (String::new(), raw)
            }
        };
        let mut text = first.trim().to_string();
        while !text.is_empty()
            && let Some(more) = lines.next_if(|next| continues(next, marker.is_some()))
        {
            text.push(' ');
            text.push_str(more.trim());
        }
        let indent = data::width(&prefix);
        let mut spans = Vec::new();
        if indent > 0 {
            spans.push(Span::styled(prefix, Style::default().fg(theme::accent())));
        }
        spans.extend(inline_spans(&text));
        let line = Line::from(spans);
        out.push(Item {
            line,
            indent: Some(indent),
        });
    }
    out
}

/// Whether a line belongs to the paragraph or list item above it.
fn continues(line: &str, in_list: bool) -> bool {
    let start = line.trim_start();
    let starts_item = match list_marker(line) {
        // "version\n3. That is all" is a sentence, not a list.
        Some((marker, _)) => in_list || marker == "•" || marker == "1.",
        None => false,
    };
    !(start.is_empty()
        || starts_item
        || heading(line).is_some()
        || start.starts_with('|')
        || start.starts_with("```"))
}

/// The level and text of a heading.
fn heading(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start_matches('#');
    let level = line.len() - text.len();
    let title = text.strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, title.trim()))
}

/// What to draw in front of a list item, and the item's text.
fn list_marker(line: &str) -> Option<(String, &str)> {
    let (marker, text) = line.trim_start().split_once(' ')?;
    let number = marker.strip_suffix(['.', ')']);
    let is_number = |n: &str| (1..=9).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    match marker {
        "-" | "*" | "+" => Some(("•".into(), text)),
        _ => number
            .filter(|n| is_number(n))
            .map(|n| (format!("{n}."), text)),
    }
}

fn wrap_page(items: &[Item], width: usize) -> Vec<Line<'static>> {
    items
        .iter()
        .flat_map(|item| wrap_item(item, width))
        .collect()
}

/// Break an item at spaces, or inside a word that is wider than a line.
pub fn wrap_item(item: &Item, width: usize) -> Vec<Line<'static>> {
    let Some(indent) = item.indent.filter(|_| item.line.width() > width) else {
        return vec![item.line.clone()];
    };
    // Leave at least a third of the pane to the text.
    let indent = if indent * 3 > width * 2 { 0 } else { indent };
    let chars: Vec<(char, Style)> = item
        .line
        .spans
        .iter()
        .flat_map(|span| span.content.chars().map(|c| (c, span.style)))
        .collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let margin = if out.is_empty() { 0 } else { indent };
        let mut end = start;
        let mut used = margin;
        while let Some((c, _)) = chars.get(end) {
            used += Span::raw(c.to_string()).width();
            if used > width {
                break;
            }
            end += 1;
        }
        end = end.max(start + 1);
        if end < chars.len() {
            // `end` itself may be the space to break at.
            let space = chars[start..=end].iter().rposition(|(c, _)| *c == ' ');
            end = space.filter(|at| *at > 0).map_or(end, |at| start + at);
        }
        let mut spans = vec![Span::raw(" ".repeat(margin))];
        for part in chars[start..end].chunk_by(|a, b| a.1 == b.1) {
            let text: String = part.iter().map(|(c, _)| c).collect();
            spans.push(Span::styled(text, part[0].1));
        }
        out.push(Line::from(spans).style(item.line.style));
        start = end;
        while chars.get(start).is_some_and(|(c, _)| *c == ' ') {
            start += 1;
        }
    }
    out
}

/// A Markdown table block, rendered with aligned columns. The first row is
/// the header; separator rows become a rule. The last column is wrapped.
fn render_table(rows: &[&str], out: &mut Vec<Item>) {
    let parse = |row: &str| -> Vec<String> {
        row.trim()
            .trim_start_matches('|')
            .trim_end_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect()
    };
    let is_separator = |cells: &[String]| {
        !cells.is_empty()
            && cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':')))
    };
    let parsed: Vec<Vec<String>> = rows.iter().map(|r| parse(r)).collect();

    let mut widths: Vec<usize> = Vec::new();
    for cells in parsed.iter().filter(|c| !is_separator(c)) {
        for (i, cell) in cells.iter().enumerate() {
            let w = plain_width(cell);
            if i >= widths.len() {
                widths.push(w);
            } else if w > widths[i] {
                widths[i] = w;
            }
        }
    }
    let total: usize = widths.iter().sum::<usize>() + widths.len().saturating_sub(1) * 2;

    let mut header_done = false;
    for cells in &parsed {
        if is_separator(cells) {
            out.push(Item {
                line: Line::styled("─".repeat(total), theme::token_style("muted")),
                indent: None,
            });
            continue;
        }
        let mut spans = Vec::new();
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw("  "));
            }
            if header_done {
                spans.extend(inline_spans(cell));
            } else {
                spans.push(Span::styled(cell.clone(), theme::title_style()));
            }
            let pad = widths
                .get(i)
                .copied()
                .unwrap_or(0)
                .saturating_sub(plain_width(cell));
            if pad > 0 && i + 1 < cells.len() {
                spans.push(Span::raw(" ".repeat(pad)));
            }
        }
        let before_last = widths.iter().take(cells.len().saturating_sub(1));
        out.push(Item {
            line: Line::from(spans),
            indent: Some(before_last.map(|w| w + 2).sum()),
        });
        header_done = true;
    }
}

/// Display width of a cell with inline markup stripped.
fn plain_width(cell: &str) -> usize {
    inline_spans(cell)
        .iter()
        .map(|s| s.content.chars().count())
        .sum()
}

/// Inline Markdown: `code`, **bold**, and [text](url) (the URL is dropped —
/// a terminal page cannot follow it anyway).
fn inline_spans(raw: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut bold = false;
    let mut code = false;
    let style_of = |bold: bool, code: bool| {
        let mut style = Style::default();
        if code {
            style = style.fg(theme::accent());
        }
        if bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        style
    };
    let mut chars = raw.chars().peekable();
    macro_rules! flush {
        ($bold:expr, $code:expr) => {
            if !current.is_empty() {
                spans.push(Span::styled(
                    std::mem::take(&mut current),
                    style_of($bold, $code),
                ));
            }
        };
    }
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                flush!(bold, code);
                code = !code;
            }
            '*' if !code && chars.peek() == Some(&'*') => {
                chars.next();
                flush!(bold, code);
                bold = !bold;
            }
            '[' if !code => {
                // [text](url) → styled text, url dropped. Not a link? emit as-is.
                let rest: String = chars.clone().collect();
                if let Some(close) = rest.find("](")
                    && let Some(end) = rest[close..].find(')')
                {
                    flush!(bold, code);
                    let text: String = rest[..close].to_string();
                    spans.push(Span::styled(
                        text,
                        Style::default()
                            .fg(theme::accent())
                            .add_modifier(Modifier::UNDERLINED),
                    ));
                    for _ in 0..close + end + 1 {
                        chars.next();
                    }
                } else {
                    current.push(c);
                }
            }
            _ => current.push(c),
        }
    }
    flush!(bold, code);
    if spans.is_empty() {
        spans.push(Span::raw(String::new()));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_page(text: &str) -> Vec<Line<'static>> {
        wrap_page(&parse_page(text), 80)
    }

    fn wrapped(text: &str, width: usize) -> Vec<String> {
        let page = wrap_page(&parse_page(text), width);
        page.iter().map(text_of).collect()
    }

    #[test]
    fn paragraph_is_joined_and_wrapped() {
        // Breaking each line on its own would leave "two" alone on a line.
        let page = wrapped("one two\nthree four\n\nfive\n", 9);
        assert_eq!(page, ["one two", "three", "four", "", "five"]);
    }

    #[test]
    fn wrapped_bullet_stays_indented() {
        let page = wrapped("- one two\n  three\n- four\n", 12);
        assert_eq!(page, ["  • one two", "    three", "  • four"]);
    }

    #[test]
    fn last_table_column_is_wrapped_under_itself() {
        let page = wrapped("| k | v |\n|---|---|\n| q | one two three |\n", 11);
        assert_eq!(page[2..], ["q  one two", "   three"]);
    }

    #[test]
    fn last_table_column_may_start_past_the_middle() {
        let page = wrapped("| wide key | v |\n|---|---|\n| q | one two |\n", 15);
        assert_eq!(page[2..], ["q         one", "          two"]);
    }

    #[test]
    fn code_is_not_wrapped() {
        let page = wrapped("```\na long line of code\n```\n", 8);
        assert_eq!(page, ["  a long line of code"]);
    }

    #[test]
    fn word_wider_than_the_pane_is_broken() {
        assert_eq!(wrapped("abcdefgh\n", 3), ["abc", "def", "gh"]);
    }

    #[test]
    fn markup_keeps_its_style_across_a_break() {
        let page = wrap_page(&parse_page("**one\ntwo**\n"), 4);
        let bold = |line: &Line| {
            let mut text = line.spans.iter().filter(|s| !s.content.is_empty());
            text.all(|s| s.style.add_modifier.contains(Modifier::BOLD))
        };
        assert_eq!((page.len(), page.iter().all(bold)), (2, true));
    }

    fn text_of(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn inline_markup_becomes_spans() {
        let spans = inline_spans("run `consolier` with **care** now");
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(joined, "run consolier with care now");
        assert!(
            spans
                .iter()
                .any(|s| s.style.add_modifier.contains(Modifier::BOLD))
        );
        // A link keeps its text and drops the URL.
        let spans = inline_spans("see [the spec](SPEC.md) for more");
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(joined, "see the spec for more");
    }

    #[test]
    fn code_fence_state_survives_any_window() {
        // The whole page renders once; a slice of it can never flip state.
        let page = render_page("before\n```\ninside code\n```\nafter\n");
        assert_eq!(text_of(&page[0]), "before");
        assert_eq!(text_of(&page[1]), "  inside code");
        assert_eq!(text_of(&page[2]), "after");
        // The code line keeps its style even when "rendered" alone.
        assert_eq!(page[1].style, theme::token_style("accent"));
    }

    #[test]
    fn tables_align_and_render_cells() {
        let page =
            render_page("| key | action |\n|---|---|\n| `q` | quit |\n| `ctrl+p` | palette |\n");
        assert_eq!(page.len(), 4);
        // Columns align: both data rows place the action at the same offset.
        let row_q = text_of(&page[2]);
        let row_p = text_of(&page[3]);
        assert_eq!(
            row_q.find("quit"),
            row_p.find("palette"),
            "{row_q:?} vs {row_p:?}"
        );
        // The separator became a rule, not raw dashes-and-pipes.
        assert!(text_of(&page[1]).starts_with('─'));
        // Inline code in cells is stripped of backticks.
        assert!(!row_q.contains('`'));
    }

    #[test]
    fn numbered_list_keeps_its_items_apart() {
        let page = wrapped("1. one two\n   three\n2. four\n", 12);
        assert_eq!(page, ["  1. one two", "     three", "  2. four"]);
    }

    #[test]
    fn number_in_a_sentence_does_not_start_a_list() {
        // As in CommonMark, only 1 can start a list right below a sentence.
        assert_eq!(wrapped("up to version\n3. That is all.\n", 80).len(), 1);
    }

    #[test]
    fn nested_items_are_indented_below_their_parent() {
        let page = wrapped("- a\n  - b\n    1. c\n- d\n", 80);
        assert_eq!(page, ["  • a", "    • b", "      1. c", "  • d"]);
    }

    #[test]
    fn star_starts_a_bullet_but_bold_text_does_not() {
        let page = wrapped("* a\n* b\n\n**c** d\n", 80);
        assert_eq!(page, ["  • a", "  • b", "", "c d"]);
    }

    #[test]
    fn smaller_heading_has_no_hash_signs() {
        let page = render_page("### Small `x`\ntext\n");
        assert_eq!(text_of(&page[0]), "Small x");
        assert!(page[0].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(text_of(&page[1]), "text");
    }

    #[test]
    fn hash_without_a_space_is_not_a_heading() {
        assert_eq!(wrapped("#42 is open\n", 80), ["#42 is open"]);
    }

    #[test]
    fn unfinished_code_block_is_shown_to_its_end() {
        assert_eq!(wrapped("```\na\n\n- b\n", 80), ["  a", "  ", "  - b"]);
    }

    #[test]
    fn unfinished_table_shows_what_it_has() {
        let page = wrapped("| a | b |\n|---|---|\n| 1\n", 80);
        assert_eq!(page, ["a  b", "────", "1"]);
    }

    #[test]
    fn tab_is_not_lost() {
        assert_eq!(wrapped("```\na\tb\n```\n", 80), ["  a    b"]);
    }
}
