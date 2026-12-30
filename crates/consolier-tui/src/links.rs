//! Web addresses on the screen become links the terminal can open.

use std::num::NonZeroU16;
use std::ops::Range;

use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::data;

/// Enough of a cut line to find the end of an address in it. Printed JSON may
/// be one very long line.
const MAX_CUT: usize = 2000;

/// What a screen knows about its links and cannot be seen on it: where an
/// address leads that is cut or wrapped.
#[derive(Default)]
pub struct Links {
    links: Vec<Link>,
}

/// A piece of one line that is, or must not become, a link.
struct Link {
    y: u16,
    /// The first column, and the one after the last.
    start: u16,
    end: u16,
    text: String,
    /// `None` if it is not known where it leads.
    address: Option<String>,
}

/// An address in a text, without the punctuation after it.
struct Address {
    symbols: Vec<String>,
    /// In characters of the text.
    range: Range<usize>,
    /// `None` if a part is or may be masked or missing.
    link: Option<String>,
}

type Row<'a> = Vec<(u16, &'a str)>;

impl Links {
    /// Find the addresses in an area that was drawn with this text, wrapped if
    /// it is higher than one line.
    pub fn find(&mut self, buffer: &Buffer, area: Rect, text: &str) {
        let area = area.intersection(buffer.area);
        if !text.contains("://") || area.is_empty() {
            return;
        }
        let rows: Vec<Row> = area.rows().map(|row| symbols_in(buffer, row)).collect();
        let mut found = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            let symbols: Vec<&str> = row.iter().map(|(_, s)| *s).collect();
            for word in words_with_address(&symbols) {
                found.push((y, symbols[word.clone()].to_vec(), word));
            }
        }
        // A long text can have thousands of addresses that are not visible.
        let mut starts: Vec<String> = found.iter().map(|(_, shown, _)| start_of(shown)).collect();
        starts.dedup();
        let lines = text.lines();
        let lines = lines.filter(|line| starts.iter().any(|start| line.contains(start)));
        let known: Vec<Address> = lines.flat_map(addresses).collect();

        for (y, shown, word) in found {
            // More than one is possible if they start the same.
            let mut fits: Vec<_> = known
                .iter()
                .filter_map(|a| Some((pieces(a, &shown, &rows, y, &word, area)?, &a.link)))
                .collect();
            let Some((pieces, link)) = fits.pop() else {
                // It was drawn differently from how it is.
                let start = rows[y][word.start].0;
                let end = rows[y].get(word.end).map_or(area.right(), |(x, _)| *x);
                self.push(buffer, area.y + y as u16, start..end, None);
                continue;
            };
            let certain = fits.iter().all(|(_, other)| *other == link);
            for (row, columns) in pieces {
                let address = link.clone().filter(|_| certain);
                self.push(buffer, area.y + row as u16, columns, address);
            }
        }
    }

    /// The same for lines that are cut at the edge of the area, one per row.
    pub fn find_lines<'a>(
        &mut self,
        buffer: &Buffer,
        area: Rect,
        lines: impl IntoIterator<Item = &'a str>,
    ) {
        for (row, line) in area.rows().zip(lines) {
            let length = usize::from(area.width) + MAX_CUT;
            match line.char_indices().nth(length) {
                Some((end, _)) => self.find(buffer, row, &format!("{}…", &line[..end])),
                None => self.find(buffer, row, line),
            }
        }
    }

    /// A link whose text is not its address, or text that must not be a link.
    /// The columns may end outside of the area.
    pub fn add(
        &mut self,
        buffer: &Buffer,
        line: Rect,
        columns: &Range<u16>,
        address: Option<&str>,
    ) {
        let line = line.intersection(buffer.area);
        let start = line.x.saturating_add(columns.start).min(line.right());
        let end = line.x.saturating_add(columns.end).min(line.right());
        if !line.is_empty() && start < end {
            self.push(buffer, line.y, start..end, address.map(String::from));
        }
    }

    pub fn append(&mut self, other: Links) {
        self.links.extend(other.links);
    }

    fn push(&mut self, buffer: &Buffer, y: u16, columns: Range<u16>, address: Option<String>) {
        self.links.push(Link {
            y,
            text: text_at(buffer, y, &columns),
            start: columns.start,
            end: columns.end,
            address,
        });
    }

    /// Draw the links, and those that can be seen in full anywhere else on the
    /// screen. An address that may be cut off is not one of them: a wrong
    /// address is worse than no link.
    pub fn mark(mut self, buffer: &mut Buffer) {
        // A window may have been drawn over them.
        self.links
            .retain(|l| text_at(buffer, l.y, &(l.start..l.end)) == l.text);
        for row in buffer.area.rows() {
            for link in visible_links(buffer, row) {
                let taken = |l: &Link| l.y == link.y && l.start < link.end && link.start < l.end;
                if !self.links.iter().any(taken) {
                    self.links.push(link);
                }
            }
        }
        for link in &self.links {
            link.draw(buffer);
        }
    }
}

impl Link {
    fn draw(&self, buffer: &mut Buffer) {
        let Some(address) = &self.address else {
            return;
        };
        // Each part with its own style; the terminal takes those with the same
        // id as one link. The second cell of a wide character has no style.
        let line = Rect::new(self.start, self.y, self.end - self.start, 1);
        let mut parts: Vec<(Range<u16>, Style, String)> = Vec::new();
        for (x, symbol) in symbols_in(buffer, line) {
            let style = buffer[(x, self.y)].style();
            match parts.last_mut() {
                Some((_, same, text)) if *same == style => text.push_str(symbol),
                last => {
                    if let Some((columns, _, _)) = last {
                        columns.end = x;
                    }
                    parts.push((x..self.end, style, symbol.to_string()));
                }
            }
        }
        for (columns, _, text) in parts {
            for x in columns.clone() {
                let cell = &mut buffer[(x, self.y)];
                cell.modifier |= Modifier::UNDERLINED;
                // Makes it be drawn again once the link is gone.
                cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
            }
            // The first cell draws the whole part, so that it is never drawn
            // halfway. That it is wider makes the other cells be left out.
            let first = &mut buffer[(columns.start, self.y)];
            first.set_symbol(&format!(
                "\x1b]8;id=url;{address}\x1b\\{text}\x1b]8;;\x1b\\"
            ));
            if let Some(width) = NonZeroU16::new(columns.end - columns.start) {
                first.set_diff_option(CellDiffOption::ForcedWidth(width));
            }
        }
    }
}

/// Where a link leads, if it is a complete web address.
pub fn web_address(address: &str) -> Option<String> {
    let found = addresses(address).into_iter().next()?;
    (found.range.start == 0 && found.symbols.concat() == address).then_some(found.link)?
}

/// The web addresses in a line of text: where they are in characters, and
/// where they lead if that is known.
pub fn addresses_in(line: &str) -> Vec<(Range<usize>, Option<String>)> {
    let found = addresses(line).into_iter();
    found.map(|a| (a.range, a.link)).collect()
}

fn addresses(line: &str) -> Vec<Address> {
    if !line.contains("://") {
        return Vec::new();
    }
    // Its characters keep their positions.
    let line = line.replace(char::is_control, " ");
    let span = Span::raw(line);
    let symbols: Vec<&str> = span
        .styled_graphemes(Style::default())
        .map(|grapheme| grapheme.symbol)
        .collect();
    let chars = |symbols: &[&str]| symbols.iter().map(|s| s.chars().count()).sum::<usize>();
    // How far the characters are counted.
    let (mut counted, mut start) = (0, 0);
    let mut found = Vec::new();
    for word in words_with_address(&symbols) {
        start += chars(&symbols[counted..word.start]);
        counted = word.start;
        let hidden = may_go_on(&symbols[word.end..]);
        let shown = &symbols[word];
        let length = match hidden {
            true => shown.len(),
            false => length_without_punctuation(shown),
        };
        let address = &shown[..length];
        found.push(Address {
            symbols: address.iter().map(|s| s.to_string()).collect(),
            range: start..start + chars(address),
            link: (!hidden).then(|| encoded(&address.concat())),
        });
    }
    found
}

/// Where the address is on the screen, if it can be the one that starts at
/// `found` in line `y`: the line and columns of each of its pieces.
fn pieces(
    address: &Address,
    shown: &[&str],
    rows: &[Row],
    y: usize,
    found: &Range<usize>,
    area: Rect,
) -> Option<Vec<(usize, Range<u16>)>> {
    let columns = |row: &Row, cells: Range<usize>| {
        let end = row.get(cells.end).map_or(area.right(), |(x, _)| *x);
        row[cells.start].0..end
    };
    let whole = &address.symbols[..];
    let same = std::iter::zip(whole, shown).all(|(a, b)| a == b);
    if !same {
        return None;
    }
    if whole.len() == shown.len() || whole.len() == length_without_punctuation(shown) {
        let cells = found.start..found.start + whole.len();
        return Some(vec![(y, columns(&rows[y], cells))]);
    }

    let mut rest = whole.get(shown.len()..)?;
    let mut pieces = vec![(y, columns(&rows[y], found.clone()))];
    if rows[y].get(found.end).is_some_and(|(_, s)| *s == "…") {
        return Some(pieces);
    }
    let mut row = y;
    let mut end = found.end;
    loop {
        // Does the line end here because the next character has no room?
        let used = rows[row].get(end).map_or(area.right(), |(x, _)| *x);
        if usize::from(area.right() - used) >= data::width(&rest[0]) {
            return None;
        }
        row += 1;
        let Some(next) = rows.get(row) else {
            return Some(pieces);
        };
        let start = next.iter().position(|(_, s)| *s != " ")?;
        let same = next[start..].iter().zip(rest);
        let length = same.take_while(|((_, a), b)| a == b).count();
        if length == 0 {
            return None;
        }
        end = start + length;
        pieces.push((row, columns(next, start..end)));
        rest = &rest[length..];
        if rest.is_empty() {
            // Not if the one on the screen is longer.
            let after = next[end..].iter().map(|(_, s)| *s);
            let mut after = after.take_while(|s| in_address(s));
            return after.all(ends_word).then_some(pieces);
        }
    }
}

/// What a line that contains this address must contain.
fn start_of(shown: &[&str]) -> String {
    shown[..length_without_punctuation(shown)].concat()
}

fn text_at(buffer: &Buffer, y: u16, columns: &Range<u16>) -> String {
    let width = columns.end - columns.start;
    let row = symbols_in(buffer, Rect::new(columns.start, y, width, 1));
    row.into_iter().map(|(_, symbol)| symbol).collect()
}

/// The characters in a row, and their columns.
fn symbols_in(buffer: &Buffer, row: Rect) -> Row<'_> {
    let mut symbols = Vec::new();
    let mut x = row.left();
    while x < row.right() {
        let cell = &buffer[(x, row.y)];
        symbols.push((x, cell.symbol()));
        // The second cell of a wide character is empty.
        x += cell.cell_width().max(1);
    }
    symbols
}

fn visible_links(buffer: &Buffer, row: Rect) -> Vec<Link> {
    let cells = symbols_in(buffer, row);
    let symbols: Vec<&str> = cells.iter().map(|(_, s)| *s).collect();
    let mut links = Vec::new();
    for word in words_with_address(&symbols) {
        let after = &symbols[word.end..];
        if after.is_empty() || may_go_on(after) {
            continue;
        }
        let length = length_without_punctuation(&symbols[word.clone()]);
        let text = symbols[word.start..word.start + length].concat();
        links.push(Link {
            y: row.y,
            start: cells[word.start].0,
            end: cells[word.start + length].0,
            address: Some(encoded(&text)),
            text,
        });
    }
    links
}

/// Addresses, up to the end of the word they are in.
fn words_with_address(symbols: &[&str]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < symbols.len() {
        let length = symbols[at..].iter().take_while(|s| in_address(s)).count();
        if let Some(start) = start_of_address(&symbols[at..at + length]) {
            let word = at + start..at + length;
            let emphasized = symbols[..word.start].last() == Some(&"*");
            let end = word.end - usize::from(emphasized) * emphasis_after(&symbols[word.clone()]);
            found.push(word.start..end);
        }
        at += length.max(1);
    }
    found
}

/// How much of a word is the end of `*emphasis*` and the punctuation after it.
fn emphasis_after(word: &[&str]) -> usize {
    let end = word.iter().rev().take_while(|s| ends_word(s)).count();
    let end = &word[word.len() - end..];
    let star = end.iter().position(|s| *s == "*");
    star.map_or(0, |at| end.len() - at)
}

/// Can this be part of an address? Quotes and `<>` never are.
fn in_address(symbol: &str) -> bool {
    symbol.chars().next().is_some_and(|c| match c {
        '"' | '\'' | '`' | '<' | '>' | '\\' | '^' | '{' | '|' | '}' => false,
        _ => c.is_ascii_graphic() || (!c.is_ascii() && c.is_alphanumeric()),
    })
}

/// Can there be more of an address than what was found, before this text? A
/// part of it may be hidden, or have characters that should be encoded.
fn may_go_on(after: &[&str]) -> bool {
    let Some(first) = after.first().and_then(|s| s.chars().next()) else {
        return false;
    };
    let next = after.get(1);
    let word_follows = || next.is_some_and(|s| in_address(s) && !ends_word(s));
    match first {
        // The mark of a cut text, a masked secret, and the edge of a panel.
        '…' | '•' | '\u{2500}'..='\u{259f}' => true,
        // `{id}`, and `&` as some programs write it in JSON.
        '{' => true,
        '\\' => next == Some(&"u"),
        // `<id>`, but not `</loc>`.
        '<' => next.is_some_and(|s| s.starts_with(char::is_alphabetic)),
        // Closing quotes and dashes, if they are not inside of a word.
        '\'' | '`' | '|' | '^' | '}' => word_follows(),
        '‘' | '’' | '“' | '”' | '«' | '»' | '‹' | '›' | '–' | '—' => {
            word_follows()
        }
        // Chinese and Japanese punctuation has no space after it.
        '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ff20}' => false,
        c => !c.is_ascii() && !c.is_whitespace(),
    }
}

/// The position of an address in a word such as `(https://example.com)`.
fn start_of_address(word: &[&str]) -> Option<usize> {
    (0..word.len()).find(|&i| {
        let own_word = i == 0 || !word[i - 1].starts_with(char::is_alphanumeric);
        let rest = &word[i..];
        let host = ["https://", "http://"].iter().find_map(|scheme| {
            let matches = rest.len() > scheme.len() && rest[..scheme.len()].concat() == *scheme;
            matches.then(|| rest[scheme.len()])
        });
        own_word && host.is_some_and(|h| h == "[" || h.starts_with(char::is_alphanumeric))
    })
}

/// Punctuation at the end belongs to the text around the address, and so does
/// a closing bracket that is not opened in it.
fn length_without_punctuation(address: &[&str]) -> usize {
    // How many more brackets are closed than opened.
    let extra = |open, close| {
        let count = |symbol| address.iter().filter(|s| **s == symbol).count();
        count(close).saturating_sub(count(open))
    };
    let (mut round, mut square) = (extra("(", ")"), extra("[", "]"));
    let mut length = address.len();
    while length > 0 {
        match address[length - 1] {
            ")" if round > 0 => round -= 1,
            "]" if square > 0 => square -= 1,
            symbol if is_punctuation(symbol) => {}
            _ => break,
        }
        length -= 1;
    }
    length
}

fn ends_word(symbol: &str) -> bool {
    is_punctuation(symbol) || matches!(symbol, ")" | "]" | "*")
}

fn is_punctuation(symbol: &str) -> bool {
    matches!(symbol, "." | "," | ";" | ":" | "!" | "?")
}

/// A link may only contain ASCII; other characters are percent-encoded.
fn encoded(address: &str) -> String {
    let bytes = address.bytes().map(|byte| match byte.is_ascii() {
        true => char::from(byte).to_string(),
        false => format!("%{byte:02X}"),
    });
    bytes.collect()
}

#[cfg(test)]
mod tests {
    use ratatui::widgets::{Block, Clear, Paragraph, Widget};

    use super::*;

    fn mark(buffer: &mut Buffer) {
        Links::default().mark(buffer);
    }

    fn screen(lines: &[&str]) -> Buffer {
        let mut buffer = Buffer::with_lines(lines.iter().copied());
        mark(&mut buffer);
        buffer
    }

    /// Where each link leads, and the text it is on.
    fn links(buffer: &Buffer) -> Vec<(String, String)> {
        let cells = buffer.content.iter().map(|cell| cell.symbol());
        let links = cells.filter_map(|symbol| {
            let (address, rest) = symbol
                .strip_prefix("\x1b]8;id=url;")?
                .split_once("\x1b\\")?;
            let text = rest
                .strip_suffix("\x1b]8;;\x1b\\")
                .expect("the link is closed");
            Some((address.to_string(), text.to_string()))
        });
        links.collect()
    }

    /// The addresses linked in a line with space around it.
    fn linked(line: &str) -> Vec<String> {
        let links = links(&screen(&[&format!(" {line}   ")]));
        links.into_iter().map(|(address, _)| address).collect()
    }

    #[test]
    fn address_is_linked_to_itself() {
        let buffer = screen(&["see https://example.com/a?b=1&c=%20#d now"]);
        let address = "https://example.com/a?b=1&c=%20#d".to_string();
        assert_eq!(links(&buffer), [(address.clone(), address)]);
    }

    #[test]
    fn addresses_on_one_line_are_separate_links() {
        let found = linked("http://10.0.0.5:8080/x https://b.example");
        assert_eq!(found, ["http://10.0.0.5:8080/x", "https://b.example"]);
    }

    #[test]
    fn punctuation_after_an_address_is_not_part_of_it() {
        for line in [
            "https://a.example/x.",
            "https://a.example/x, and",
            "https://a.example/x?!",
            "(https://a.example/x)",
            "(see https://a.example/x).",
            "<https://a.example/x>",
            r#"{"url":"https://a.example/x"}"#,
            "'https://a.example/x'",
            "[text](https://a.example/x)",
            "https://a.example/x。",
        ] {
            assert_eq!(linked(line), ["https://a.example/x"], "{line}");
        }
    }

    #[test]
    fn brackets_of_the_address_are_part_of_it() {
        let page = "https://en.wikipedia.org/wiki/Queue_(data_type)";
        assert_eq!(linked(page), [page]);
        assert_eq!(linked("http://[::1]:80"), ["http://[::1]:80"]);
    }

    #[test]
    fn wide_characters_are_encoded_and_do_not_move_the_link() {
        let buffer = screen(&["東 https://a.example/東/x end "]);
        let links = links(&buffer);
        let wanted = ("https://a.example/%E6%9D%B1/x", "https://a.example/東/x");
        assert_eq!(links, [(wanted.0.to_string(), wanted.1.to_string())]);
        // 東 and the space before it take three columns, the text 22.
        let width = 22.try_into().unwrap();
        assert_eq!(
            buffer[(3, 0)].diff_option,
            CellDiffOption::ForcedWidth(width)
        );
    }

    #[test]
    fn address_that_may_be_incomplete_is_not_linked() {
        assert_eq!(linked("https://a.example/lon…"), [""; 0]);
        assert_eq!(linked("https://a.example/x│next panel"), [""; 0]);
        assert_eq!(links(&screen(&["at https://a.example/x"])), []);
    }

    #[test]
    fn address_that_may_go_on_after_an_unusual_character_is_not_linked() {
        for line in [
            r#"{"url":"https://a.example/x?a=1\u0026b=2"}"#,
            "https://a.example/Hodgkin–Huxley_model",
            "https://a.example/Schrödinger's_cat",
            "https://a.example/Schrödinger’s_cat",
            "https://a.example/{id}/x",
            "https://a.example/<id>/x",
            "https://a.example/🎉",
            "https://a.example/a|b",
        ] {
            assert_eq!(linked(line), [""; 0], "{line}");
        }
    }

    #[test]
    fn quote_or_dash_after_an_address_ends_it() {
        for line in [
            "<loc>https://a.example/x</loc>",
            "*https://a.example/x*",
            "(see *https://a.example/x*).",
            "“https://a.example/x”, he said",
            "‘https://a.example/x’",
            "`https://a.example/x`.",
            "{'at':'https://a.example/x'}",
            r#"<a href="https://a.example/x">here</a>"#,
            r#""see https://a.example/x\nnext""#,
            "https://a.example/x – the page",
            "https://a.example/x。次",
        ] {
            assert_eq!(linked(line), ["https://a.example/x"], "{line}");
        }
    }

    #[test]
    fn address_with_a_masked_secret_is_not_linked() {
        assert_eq!(linked("https://me:•••@a.example/x"), [""; 0]);
        assert_eq!(linked("https://a.example/x?token=•••&y=1"), [""; 0]);
    }

    #[test]
    fn other_text_is_not_linked() {
        for line in [
            "ftp://a.example/x",
            "10.42.0.52",
            "a.example/x",
            "https://",
            "https:// a.example",
            "https://...",
            "xhttps://a.example",
        ] {
            assert_eq!(linked(line), [""; 0], "{line}");
        }
    }

    #[test]
    fn link_is_underlined_and_keeps_its_colors() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 30, 1));
        let style = Style::new().red().bold();
        buffer.set_string(1, 0, "https://a.example now", style);
        mark(&mut buffer);
        assert_eq!(buffer[(1, 0)].fg, ratatui::style::Color::Red);
        assert_eq!(
            buffer[(1, 0)].modifier,
            Modifier::BOLD | Modifier::UNDERLINED
        );
        assert_eq!(buffer[(18, 0)].modifier, Modifier::BOLD);
    }

    #[test]
    fn text_in_place_of_a_link_is_drawn_completely() {
        let before = screen(&["https://a.example/x   "]);
        // The same characters, which are no longer a complete address.
        let mut after = Buffer::with_lines(["https://a.example/x…  "]);
        mark(&mut after);
        let drawn: String = before.diff(&after).iter().map(|c| c.2.symbol()).collect();
        assert_eq!(drawn, "https://a.example/x…");
    }

    #[test]
    fn link_that_stays_is_not_drawn_again() {
        let same = || screen(&["https://a.example/x   "]);
        assert_eq!(same().diff(&same()), []);
    }

    #[test]
    fn thousands_of_brackets_after_an_address_do_not_take_long() {
        let line = format!("https://a.example/{}", ")".repeat(50_000));
        let started = std::time::Instant::now();
        let found = addresses_in(&line);
        assert_eq!(found, [(0..18, Some("https://a.example/".to_string()))]);
        // Much longer, if every bracket is compared with all others.
        assert!(started.elapsed().as_secs() < 5);
    }

    #[test]
    fn each_part_of_a_link_keeps_its_style() {
        let mut buffer = Buffer::with_lines(["plain bold  "]);
        buffer.set_style(Rect::new(6, 0, 4, 1), Modifier::BOLD);
        let mut marks = Links::default();
        marks.add(&buffer, buffer.area, &(0..10), Some("https://a.example"));
        marks.mark(&mut buffer);
        let to = || "https://a.example".to_string();
        let wanted = [(to(), "plain ".to_string()), (to(), "bold".to_string())];
        assert_eq!(links(&buffer), wanted);
        assert!(buffer[(6, 0)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn underlined_text_in_place_of_a_link_is_drawn_again() {
        let page = |linked: Range<u16>| {
            let mut buffer = Buffer::with_lines(["one two  "]);
            let area = buffer.area;
            buffer.set_style(Rect::new(0, 0, 7, 1), Modifier::UNDERLINED);
            let mut links = Links::default();
            links.add(&buffer, area, &linked, Some("https://a.example"));
            links.mark(&mut buffer);
            buffer
        };
        let (before, after) = (page(0..7), page(0..3));
        let drawn: Vec<u16> = before.diff(&after).iter().map(|c| c.0).collect();
        assert_eq!(drawn, [0, 3, 4, 5, 6]);
    }

    #[test]
    fn link_partly_behind_a_window_is_not_a_link() {
        let mut buffer = Buffer::with_lines(["https://a.example/xyz   "; 3]);
        let window = Rect::new(12, 0, 8, 3);
        Clear.render(window, &mut buffer);
        Paragraph::new("sure?")
            .block(Block::bordered())
            .render(window, &mut buffer);
        mark(&mut buffer);
        assert_eq!(links(&buffer), []);
    }
}
