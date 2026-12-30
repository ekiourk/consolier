//! `?`: the documentation, inside the binary. The same Markdown files that
//! build the web book are embedded at compile time, so the help always
//! matches the running version.
//!
//! Pages are parsed ONCE into styled lines, wrapped to the width of the pane,
//! and the viewport scrolls over the result. Styling state (code fences, table blocks) must never be computed
//! from the visible window: whatever opened a block may have scrolled away.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};

use crate::app::Nav;
use crate::theme;

const PAGES: &[(&str, &str)] = &[
    (
        "Using the TUI",
        include_str!("../../../../docs/USING_THE_TUI.md"),
    ),
    ("Quickstart", include_str!("../../../../docs/QUICKSTART.md")),
    ("Philosophy", include_str!("../../../../docs/PHILOSOPHY.md")),
    ("The deck spec", include_str!("../../../../docs/SPEC.md")),
    ("Plugins", include_str!("../../../../docs/PLUGINS.md")),
];

/// A line before wrapping: a heading, a whole paragraph or bullet, a table
/// row or a line of code.
struct Item {
    line: Line<'static>,
    /// Where wrapped lines start; `None` keeps the line as it is (code).
    indent: Option<usize>,
}

pub struct HelpScreen {
    page: ListState,
    parsed: Vec<Vec<Item>>,
    /// The page drawn last, wrapped, and what it was wrapped for.
    wrapped: Vec<Line<'static>>,
    wrapped_for: Option<(usize, usize)>,
    scroll: Option<usize>,
}

impl HelpScreen {
    pub fn new() -> Self {
        let mut page = ListState::default();
        page.select(Some(0));
        HelpScreen {
            page,
            parsed: PAGES.iter().map(|(_, text)| parse_page(text)).collect(),
            wrapped: Vec::new(),
            wrapped_for: None,
            scroll: Some(0),
        }
    }

    fn page_index(&self) -> usize {
        self.page.selected().unwrap_or(0).min(PAGES.len() - 1)
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Nav {
        let lines = self.wrapped.len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(1) => {
                return Nav::Back;
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => {
                let i = self.page.selected().unwrap_or(0);
                self.page.select(Some(i.saturating_sub(1)));
                self.scroll = Some(0);
            }
            KeyCode::Right | KeyCode::Char('L') | KeyCode::Tab => {
                let i = self.page.selected().unwrap_or(0);
                self.page.select(Some((i + 1).min(PAGES.len() - 1)));
                self.scroll = Some(0);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let cur = self.scroll.unwrap_or(lines);
                self.scroll = Some(cur.saturating_sub(1));
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = self.scroll.unwrap_or(lines) + 1;
                self.scroll = (next < lines).then_some(next);
            }
            KeyCode::PageUp => {
                let cur = self.scroll.unwrap_or(lines);
                self.scroll = Some(cur.saturating_sub(20));
            }
            KeyCode::PageDown => {
                let next = self.scroll.unwrap_or(lines) + 20;
                self.scroll = (next < lines).then_some(next);
            }
            KeyCode::Home | KeyCode::Char('g') => self.scroll = Some(0),
            KeyCode::End | KeyCode::Char('G') => self.scroll = None,
            _ => {}
        }
        Nav::None
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, bar] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Length(20), Constraint::Fill(1)]).areas(main);

        let items: Vec<ListItem> = PAGES.iter().map(|(name, _)| ListItem::new(*name)).collect();
        frame.render_stateful_widget(
            List::new(items)
                .block(Block::bordered().title(" help "))
                .highlight_style(theme::selected_style()),
            left,
            &mut self.page,
        );

        let idx = self.page_index();
        let width = right.width.saturating_sub(2) as usize;
        if self.wrapped_for != Some((idx, width)) {
            self.wrapped = wrap_page(&self.parsed[idx], width);
            self.wrapped_for = Some((idx, width));
        }
        let all = &self.wrapped;
        let visible = right.height.saturating_sub(2) as usize;
        let (start, end) = super::run::scroll_window(self.scroll, all.len(), visible);
        if let Some(s) = self.scroll.as_mut() {
            *s = end;
        }
        frame.render_widget(
            Paragraph::new(all[start..end].to_vec())
                .block(Block::bordered().title(format!(" {} ", PAGES[idx].0))),
            right,
        );
        super::hint_bar(
            frame,
            bar,
            " ←→/tab page   jk scroll   g/G top/bottom   esc close",
        );
    }
}

/// Parse one whole Markdown page. The lines of a paragraph or bullet become
/// one item, so that they can be wrapped to any width.
fn parse_page(text: &str) -> Vec<Item> {
    let mut out = Vec::new();
    let mut in_code = false;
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
        let heading = theme::title_style();
        let (line, indent) = if let Some(h) = raw.strip_prefix("# ") {
            let style = heading.add_modifier(Modifier::UNDERLINED);
            (Line::styled(h.to_string(), style), 0)
        } else if let Some(h) = raw.strip_prefix("## ") {
            (Line::styled(h.to_string(), heading), 0)
        } else {
            let (bullet, first) = match raw.strip_prefix("- ") {
                Some(item) => (Some("  • "), item),
                None => (None, raw),
            };
            let mut text = first.trim().to_string();
            while !text.is_empty()
                && let Some(more) = lines.next_if(|next| continues(next))
            {
                text.push(' ');
                text.push_str(more.trim());
            }
            let mut spans = Vec::new();
            if let Some(bullet) = bullet {
                spans.push(Span::styled(bullet, Style::default().fg(theme::accent())));
            }
            spans.extend(inline_spans(&text));
            (Line::from(spans), if bullet.is_some() { 4 } else { 0 })
        };
        out.push(Item {
            line,
            indent: Some(indent),
        });
    }
    out
}

/// Whether a line belongs to the paragraph or bullet above it.
fn continues(line: &str) -> bool {
    let line = line.trim_start();
    let starts_new = ["- ", "# ", "## ", "|", "```"];
    !line.is_empty() && !starts_new.iter().any(|start| line.starts_with(start))
}

fn wrap_page(items: &[Item], width: usize) -> Vec<Line<'static>> {
    items
        .iter()
        .flat_map(|item| wrap_item(item, width))
        .collect()
}

/// Break an item at spaces, or inside a word that is wider than a line.
fn wrap_item(item: &Item, width: usize) -> Vec<Line<'static>> {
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

    #[test]
    fn everything_but_code_fits_an_80_column_terminal() {
        for (name, text) in PAGES {
            let items = parse_page(text);
            for item in items.iter().filter(|item| item.indent.is_some()) {
                for line in wrap_item(item, 58) {
                    assert!(line.width() <= 58, "{name}: {}", text_of(&line));
                }
            }
        }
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
}
