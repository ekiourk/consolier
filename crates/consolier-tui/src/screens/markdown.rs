//! Markdown drawn in the terminal: the help pages and the `markdown` widget.
//!
//! A text is parsed ONCE into styled lines, wrapped to the width of the pane,
//! and the viewport scrolls over the result. Styling state (code fences, table
//! blocks) must never be computed from the visible window: whatever opened a
//! block may have scrolled away.

use std::ops::Range;

use consolier_core::Redactor;
use ratatui::buffer::{Buffer, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use super::json;
use crate::data;
use crate::links::{self, Links};
use crate::theme;

#[derive(Default)]
pub struct Markdown {
    items: Vec<Item>,
    /// `items` wrapped to `width`.
    wrapped: Vec<Line<'static>>,
    /// The columns of the links in each wrapped line, and where they lead.
    links: Vec<Vec<(Range<u16>, Option<String>)>>,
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
        let text = data::printable(&text);
        if !is_data {
            return Markdown::new(&text);
        }
        let item = |line: &str| {
            let indent = line.len() - line.trim_start().len() + 2;
            Item::new(json::colored(line), Some(indent), Vec::new())
        };
        Markdown {
            items: text.lines().map(item).collect(),
            ..Markdown::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn lines(&mut self, width: usize) -> &[Line<'static>] {
        if self.width != Some(width) {
            let lines = self.items.iter().flat_map(|item| wrap_item(item, width));
            (self.wrapped, self.links) = lines.unzip();
            self.width = Some(width);
        }
        &self.wrapped
    }

    /// Tell where the links lead, after these lines were drawn in this area.
    pub fn find_links(&self, shown: Range<usize>, buffer: &Buffer, area: Rect, out: &mut Links) {
        for (row, links) in area.rows().zip(&self.links[shown]) {
            for (columns, address) in links {
                out.add(buffer, row, columns, address.as_deref());
            }
        }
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
    links: ItemLinks,
}

/// Where links are in a line, in characters and in order, and where they lead.
/// `None` is for an address that must not become a link.
type ItemLinks = Vec<(Range<usize>, Option<String>)>;

impl Item {
    /// Addresses in the text are links too, next to those from the markup.
    fn new(line: Line<'static>, indent: Option<usize>, mut links: ItemLinks) -> Self {
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let mut found = links::addresses_in(&text);
        // Those from the markup are in order.
        found.retain(|(found, _)| {
            let next = links.partition_point(|(l, _)| l.end <= found.start);
            links.get(next).is_none_or(|(l, _)| found.end <= l.start)
        });
        links.extend(found);
        links.sort_by_key(|(l, _)| l.start);
        Item {
            line,
            indent,
            links,
        }
    }
}

/// Parse one whole Markdown page. The lines of a paragraph or bullet become
/// one item, so that they can be wrapped to any width.
pub fn parse_page(text: &str) -> Vec<Item> {
    let mut out = Vec::new();
    // How many backticks opened the code block we are in.
    let mut fence: Option<usize> = None;
    // Where the list items around the current line start.
    let mut levels: Vec<usize> = Vec::new();
    let text = data::printable(text);
    let mut lines = text.lines().peekable();
    while let Some(raw) = lines.next() {
        if let Some(opened) = fence {
            let backticks = raw.trim();
            if backticks.len() >= opened && backticks.chars().all(|c| c == '`') {
                fence = None;
                continue;
            }
            let line = Line::styled(format!("  {raw}"), theme::token_style("accent"));
            out.push(Item::new(line, None, Vec::new()));
            continue;
        }
        fence = fence_of(raw);
        if fence.is_some() {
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
            let title = inline_text(title);
            let line = Line::from(title.spans).style(style);
            out.push(Item::new(line, Some(0), title.links));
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
        let mut line = Inline::default();
        if indent > 0 {
            line.push(Span::styled(prefix, Style::default().fg(theme::accent())));
        }
        line.append(inline_text(&text));
        out.push(Item::new(Line::from(line.spans), Some(indent), line.links));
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
        || fence_of(line).is_some())
}

/// The number of backticks, if the line opens a code block.
fn fence_of(line: &str) -> Option<usize> {
    let line = line.trim_start();
    let language = line.trim_start_matches('`');
    let backticks = line.len() - language.len();
    (backticks >= 3 && !language.contains('`')).then_some(backticks)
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

/// A line and the columns of its links.
type Wrapped = (Line<'static>, Vec<(Range<u16>, Option<String>)>);

/// Break an item at spaces, or inside a word that is wider than a line.
pub fn wrap_item(item: &Item, width: usize) -> Vec<Wrapped> {
    // The links in some of the characters, which are drawn after a margin.
    let links = |chars: &[(char, Style)], part: Range<usize>, margin: usize| {
        let width = |part: Range<usize>| -> usize {
            // As they are drawn: an emoji can be several characters.
            let text: String = chars[part].iter().map(|(c, _)| c).collect();
            let text = Span::raw(text);
            let drawn = text.styled_graphemes(Style::default());
            drawn.map(|g| usize::from(g.symbol.cell_width())).sum()
        };
        let mut found = Vec::new();
        // How far the width is known.
        let (mut at, mut column) = (part.start, margin);
        let first = item.links.partition_point(|(l, _)| l.end <= part.start);
        let visible = item.links[first..].iter();
        for (link, address) in visible.take_while(|(l, _)| l.start < part.end) {
            let from = link.start.max(part.start);
            let to = link.end.min(part.end);
            let start = column + width(at..from);
            let end = start + width(from..to);
            (at, column) = (to, end);
            // Farther to the right, nothing is drawn.
            let (Ok(start), Ok(end)) = (start.try_into(), end.try_into()) else {
                break;
            };
            found.push((start..end, address.clone()));
        }
        found
    };
    let chars = || -> Vec<(char, Style)> {
        let spans = item.line.spans.iter();
        spans
            .flat_map(|span| span.content.chars().map(|c| (c, span.style)))
            .collect()
    };
    let Some(indent) = item.indent.filter(|_| item.line.width() > width) else {
        if item.links.is_empty() {
            return vec![(item.line.clone(), Vec::new())];
        }
        let chars = chars();
        return vec![(item.line.clone(), links(&chars, 0..chars.len(), 0))];
    };
    // Leave at least a third of the pane to the text.
    let indent = if indent * 3 > width * 2 { 0 } else { indent };
    let chars = chars();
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
            let line = &chars[start..=end];
            let space = line.iter().rposition(|(c, _)| *c == ' ');
            // Not in the indentation, which would leave an empty line.
            let text = line.iter().position(|(c, _)| *c != ' ');
            end = space
                .filter(|at| Some(*at) > text)
                .map_or(end, |at| start + at);
        }
        let mut spans = vec![Span::raw(" ".repeat(margin))];
        for part in chars[start..end].chunk_by(|a, b| a.1 == b.1) {
            let text: String = part.iter().map(|(c, _)| c).collect();
            spans.push(Span::styled(text, part[0].1));
        }
        let line = Line::from(spans).style(item.line.style);
        out.push((line, links(&chars, start..end, margin)));
        start = end;
        while chars.get(start).is_some_and(|(c, _)| *c == ' ') {
            start += 1;
        }
    }
    out
}

/// A Markdown table block, rendered with aligned columns. The first row is
/// the header; a separator below it becomes a rule. The last column is wrapped.
fn render_table(rows: &[&str], out: &mut Vec<Item>) {
    let cells = |row: &&str| -> Vec<Inline> {
        let row = row.trim().trim_start_matches('|').trim_end_matches('|');
        let cells = row.split('|');
        cells.map(|c| inline_text(c.trim())).collect()
    };
    let is_rule = |row: &&str| {
        let mut cells = row.trim().trim_matches('|').split('|').map(str::trim);
        cells.all(|c| !c.is_empty() && c.chars().all(|c| matches!(c, '-' | ':')))
    };
    let has_rule = rows.get(1).is_some_and(is_rule);
    let mut parsed: Vec<Vec<Inline>> = rows.iter().map(cells).collect();
    if has_rule {
        parsed.remove(1);
    }

    let columns = parsed.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0; columns];
    for (i, cell) in parsed.iter().flat_map(|row| row.iter().enumerate()) {
        widths[i] = widths[i].max(cell.width());
    }
    let total: usize = widths.iter().sum::<usize>() + columns.saturating_sub(1) * 2;

    for (at, cells) in parsed.into_iter().enumerate() {
        let last = cells.len().saturating_sub(1);
        let mut line = Inline::default();
        for (i, cell) in cells.into_iter().enumerate() {
            let pad = widths[i] - cell.width() + 2;
            line.append(match at {
                0 => cell.patch_style(theme::title_style()),
                _ => cell,
            });
            if i < last {
                line.push(Span::raw(" ".repeat(pad)));
            }
        }
        let indent = widths[..last].iter().map(|w| w + 2).sum();
        out.push(Item::new(Line::from(line.spans), Some(indent), line.links));
        if at == 0 && has_rule {
            let rule = Line::styled("─".repeat(total), theme::token_style("muted"));
            out.push(Item::new(rule, None, Vec::new()));
        }
    }
}

/// Styled text, and the links in it.
#[derive(Default)]
struct Inline {
    spans: Vec<Span<'static>>,
    links: ItemLinks,
    /// In characters.
    length: usize,
}

impl Inline {
    fn push(&mut self, span: Span<'static>) {
        self.length += span.content.chars().count();
        self.spans.push(span);
    }

    fn append(&mut self, other: Inline) {
        let shift = |(at, address): (Range<usize>, Option<String>)| {
            (at.start + self.length..at.end + self.length, address)
        };
        self.links.extend(other.links.into_iter().map(shift));
        self.spans.extend(other.spans);
        self.length += other.length;
    }

    fn patch_style(mut self, style: Style) -> Inline {
        let spans = self.spans.into_iter();
        self.spans = spans.map(|span| span.patch_style(style)).collect();
        self
    }

    fn width(&self) -> usize {
        self.spans.iter().map(Span::width).sum()
    }
}

/// The length of some markup and what it shows.
type Markup = (usize, Inline);

/// Openers known to have no end in the rest of the text. Without this, each
/// of many would search a long text to its end.
#[derive(Default)]
struct Unclosed {
    /// Numbers of backticks.
    code: Vec<usize>,
    bold: bool,
    link: bool,
}

/// Inline Markdown: `code`, **bold**, and [text](url), which shows the text.
/// Markup without an end is text.
fn inline_text(raw: &str) -> Inline {
    let mut out = Inline::default();
    let mut unclosed = Unclosed::default();
    // Where the text that is not in a span yet starts.
    let mut plain = 0;
    let mut at = 0;
    while let Some(found) = raw[at..].find(['`', '*', '[']) {
        at += found;
        let rest = &raw[at..];
        let backticks = rest.len() - rest.trim_start_matches('`').len();
        // The length to skip if it is only text.
        let (opener, inline) = if backticks > 0 {
            (backticks, code_span(rest, backticks, &mut unclosed))
        } else if rest.starts_with("**") {
            // As in 2**10.
            let in_word = raw[..at].ends_with(char::is_alphanumeric);
            let bold = (!in_word).then(|| bold_span(rest, &mut unclosed));
            (2, bold.flatten())
        } else {
            (1, link_span(rest, &mut unclosed))
        };
        let Some((len, inner)) = inline else {
            at += opener;
            continue;
        };
        if plain < at {
            out.push(Span::raw(raw[plain..at].to_string()));
        }
        out.append(inner);
        at += len;
        plain = at;
    }
    if plain < raw.len() || out.spans.is_empty() {
        out.push(Span::raw(raw[plain..].to_string()));
    }
    out
}

/// Code ends at the same number of backticks as it starts with.
fn code_span(rest: &str, backticks: usize, unclosed: &mut Unclosed) -> Option<Markup> {
    if unclosed.code.contains(&backticks) {
        return None;
    }
    let mut at = backticks;
    while let Some(found) = rest[at..].find('`') {
        let end = at + found;
        let run = rest[end..].len() - rest[end..].trim_start_matches('`').len();
        at = end + run;
        if run == backticks {
            let code = &rest[backticks..end];
            // Spaces that keep a backtick in the code apart from the others.
            let inner = code.strip_prefix(' ').and_then(|c| c.strip_suffix(' '));
            let code = inner.filter(|c| c.contains('`')).unwrap_or(code);
            let style = Style::default().fg(theme::accent());
            let mut shown = Inline::default();
            shown.push(Span::styled(code.to_string(), style));
            return Some((at, shown));
        }
    }
    unclosed.code.push(backticks);
    None
}

fn bold_span(rest: &str, unclosed: &mut Unclosed) -> Option<Markup> {
    let text = &rest[2..];
    if unclosed.bold || text.starts_with(' ') {
        return None;
    }
    let end = text.match_indices("**").map(|(at, _)| at).find(|at| {
        let in_word = text[at + 2..].starts_with(char::is_alphanumeric);
        *at > 0 && !text[..*at].ends_with(' ') && !in_word
    });
    let Some(end) = end else {
        unclosed.bold = true;
        return None;
    };
    let bold = Style::default().add_modifier(Modifier::BOLD);
    Some((end + 4, inline_text(&text[..end]).patch_style(bold)))
}

fn link_span(rest: &str, unclosed: &mut Unclosed) -> Option<Markup> {
    let text = &rest[1..];
    let close = text.find(['[', ']'])?;
    let url = text[close..].strip_prefix("](")?;
    if unclosed.link {
        return None;
    }
    let Some(end) = end_of_target(url) else {
        unclosed.link = true;
        return None;
    };
    let link = Style::default()
        .fg(theme::accent())
        .add_modifier(Modifier::UNDERLINED);
    let mut shown = inline_text(&text[..close]).patch_style(link);
    // There may be a title after the address.
    let target = url[..end].split_whitespace().next();
    shown.links = match target.and_then(links::web_address) {
        Some(address) => vec![(0..shown.length, Some(address))],
        None => Vec::new(),
    };
    Some((1 + close + 2 + end + 1, shown))
}

/// The bracket that ends a link, after those that belong to its address.
fn end_of_target(url: &str) -> Option<usize> {
    let mut open = 0;
    for (at, c) in url.char_indices() {
        match c {
            '(' => open += 1,
            ')' if open == 0 => return Some(at),
            ')' => open -= 1,
            _ if c.is_whitespace() => break,
            _ => {}
        }
    }
    url.find(')')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap_page(items: &[Item], width: usize) -> Vec<Line<'static>> {
        let lines = items.iter().flat_map(|item| wrap_item(item, width));
        lines.map(|(line, _)| line).collect()
    }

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
        let spans = inline_text("run `consolier` with **care** now").spans;
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(joined, "run consolier with care now");
        assert!(
            spans
                .iter()
                .any(|s| s.style.add_modifier.contains(Modifier::BOLD))
        );
        // A link shows its text and not the URL.
        let spans = inline_text("see [the spec](SPEC.md) for more").spans;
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

    #[track_caller]
    fn assert_inline(raw: &str, shown: &str) {
        let spans = inline_text(raw).spans;
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, shown);
    }

    #[test]
    fn text_after_a_link_with_wide_characters_is_complete() {
        assert_inline("see [日本語](ü) and more", "see 日本語 and more");
    }

    #[test]
    fn brackets_that_are_no_link_stay() {
        assert_inline("- [ ] fix the [bug](u) now", "- [ ] fix the bug now");
        assert_inline("values[0] and [doc](u) x", "values[0] and doc x");
        assert_inline("open [ and [a](b", "open [ and [a](b");
    }

    #[test]
    fn unpaired_markup_stays() {
        assert_inline("2**10 and src/**/*.rs", "2**10 and src/**/*.rs");
        assert_inline("use ` alone", "use ` alone");
        assert_inline("a ** b ** c", "a ** b ** c");
    }

    #[test]
    fn markup_inside_code_stays() {
        assert_inline("`a**b**` and ``x ` y``", "a**b** and x ` y");
    }

    #[test]
    fn code_fenced_within_one_line_does_not_open_a_block() {
        let page = wrapped("```kubectl get pods```\n# Next\n", 80);
        assert_eq!(page, ["kubectl get pods", "Next"]);
    }

    #[test]
    fn longer_fence_can_hold_a_shorter_one() {
        let page = wrapped("````\n```\nx\n```\n````\nend\n", 80);
        assert_eq!(page, ["  ```", "  x", "  ```", "end"]);
    }

    #[test]
    fn row_of_dashes_is_only_a_rule_below_the_header() {
        let page = wrapped("| a | b |\n|---|---|\n| - | - |\n", 80);
        assert_eq!(page, ["a  b", "────", "-  -"]);
    }

    #[test]
    fn table_header_is_drawn_like_other_cells() {
        let page = wrapped("| `code` | b |\n|---|---|\n| 日本 | c |\n", 80);
        assert_eq!(page, ["code  b", "───────", "日本  c"]);
    }

    #[test]
    fn many_brackets_do_not_take_long() {
        // Took minutes when every bracket looked through the rest of the text.
        let text = "[INFO] ` ** [a]( request served from cache\n".repeat(20_000);
        let started = std::time::Instant::now();
        Markdown::new(&text).lines(80);
        assert!(started.elapsed().as_secs() < 5);
    }
}
