//! Web addresses on the screen become links the terminal can open.

use std::num::NonZeroU16;

use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::style::Modifier;

/// Turn every `http(s)` address on the screen into a link, except those that
/// may be cut off: a wrong address is worse than no link.
pub fn mark(buffer: &mut Buffer) {
    let area = buffer.area;
    for y in area.top()..area.bottom() {
        for link in links_in(buffer, y) {
            let width = link.end - link.start;
            for x in link.start..link.end {
                buffer[(x, y)].modifier |= Modifier::UNDERLINED;
            }
            // The first cell draws the whole link, so that it is never drawn in
            // part. That it is wider makes the other cells be left out, and be
            // drawn again once the link is gone.
            let (address, text) = (&link.address, &link.text);
            let first = &mut buffer[(link.start, y)];
            first.set_symbol(&format!(
                "\x1b]8;id=url;{address}\x1b\\{text}\x1b]8;;\x1b\\"
            ));
            if let Some(width) = NonZeroU16::new(width) {
                first.set_diff_option(CellDiffOption::ForcedWidth(width));
            }
        }
    }
}

struct Link {
    /// The first column, and the one after the last.
    start: u16,
    end: u16,
    text: String,
    address: String,
}

fn links_in(buffer: &Buffer, y: u16) -> Vec<Link> {
    let area = buffer.area;
    // Wide characters take two cells, and the second one is empty.
    let mut row: Vec<(u16, &str)> = Vec::new();
    let mut x = area.left();
    while x < area.right() {
        let cell = &buffer[(x, y)];
        row.push((x, cell.symbol()));
        x += cell.cell_width().max(1);
    }

    let mut links = Vec::new();
    let mut at = 0;
    while at < row.len() {
        let rest = &row[at..];
        let length = rest.iter().take_while(|(_, s)| in_address(s)).count();
        if length == 0 {
            at += 1;
            continue;
        }
        let word: Vec<&str> = rest[..length].iter().map(|(_, s)| *s).collect();
        let after = rest.get(length).map(|(_, s)| *s);
        if let Some(start) = start_of_address(&word)
            && !after.is_none_or(may_hide_the_rest)
        {
            let address = &word[start..];
            let address = &address[..length_without_punctuation(address)];
            let end = at + start + address.len();
            links.push(Link {
                start: row[at + start].0,
                end: row[end].0,
                text: address.concat(),
                address: encoded(&address.concat()),
            });
        }
        at += length;
    }
    links
}

/// Can this be part of an address? Quotes and `<>` never are.
fn in_address(symbol: &str) -> bool {
    symbol.chars().next().is_some_and(|c| match c {
        '"' | '\'' | '`' | '<' | '>' | '\\' | '^' | '{' | '|' | '}' => false,
        _ => c.is_ascii_graphic() || (!c.is_ascii() && c.is_alphanumeric()),
    })
}

/// After an address, these mean that more of it may be missing: the edge of a
/// panel, the mark of a cut text, and a masked secret.
fn may_hide_the_rest(symbol: &str) -> bool {
    symbol.starts_with(|c| matches!(c, '…' | '•' | '\u{2500}'..='\u{259f}'))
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
    let mut length = address.len();
    while length > 0 {
        let count = |symbol| address[..length].iter().filter(|s| **s == symbol).count();
        let extra = match address[length - 1] {
            "." | "," | ";" | ":" | "!" | "?" => true,
            ")" => count(")") > count("("),
            "]" => count("]") > count("["),
            _ => false,
        };
        if !extra {
            break;
        }
        length -= 1;
    }
    length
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
    use ratatui::buffer::CellDiffOption;
    use ratatui::layout::Rect;
    use ratatui::style::{Modifier, Style};
    use ratatui::widgets::{Block, Clear, Paragraph, Widget};

    use super::*;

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
