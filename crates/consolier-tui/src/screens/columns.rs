//! How wide the columns of a table are, and what a cut cell looks like.

use std::borrow::Cow;

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};

use crate::data;
use crate::links::Links;

/// Between two columns, as ratatui draws them.
const GAP: usize = 1;

/// What a column needs to show its name and all of its cells.
pub fn wanted<'a>(name: &str, cells: impl Iterator<Item = &'a str>) -> u16 {
    let widest = cells.map(needed).fold(needed(name), usize::max);
    widest.try_into().unwrap_or(u16::MAX)
}

/// The same for every column of a table.
pub fn all_wanted(names: &[String], rows: &[Vec<String>]) -> Vec<u16> {
    let columns = names.iter().enumerate();
    let widths = columns.map(|(i, name)| {
        let cells = rows.iter().filter_map(|row| row.get(i));
        wanted(name, cells.map(String::as_str))
    });
    widths.collect()
}

/// Divide `room` among the columns: short ones get what they want, and long
/// ones share the rest evenly. What nobody wants is spread over all of them.
pub fn share(wanted: &[u16], room: u16) -> Vec<u16> {
    let mut widths = vec![0; wanted.len()];
    let mut left = usize::from(room).saturating_sub(GAP * wanted.len().saturating_sub(1));

    // From the shortest, so that what one leaves is there for the longer ones.
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by_key(|&i| wanted[i]);
    for (served, &i) in order.iter().enumerate() {
        let waiting = wanted.len() - served;
        // Rounded down, so the last of equally long columns get one more.
        widths[i] = usize::from(wanted[i]).min(left / waiting);
        left -= widths[i];
    }
    let columns = wanted.len();
    for (i, width) in widths.iter_mut().enumerate() {
        *width += left / columns + usize::from(i < left % columns);
    }
    widths.into_iter().map(|w| w as u16).collect()
}

/// The text as one line of at most this width.
pub fn cut(text: &str, width: u16) -> Cow<'_, str> {
    let width = usize::from(width);
    if needed(text) <= width && !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    if width == 0 {
        return Cow::Borrowed("");
    }
    let line = text.lines().next().unwrap_or("");
    let mut shown = String::new();
    let mut used = 0;
    for c in line.chars() {
        used += data::width(c.encode_utf8(&mut [0; 4]));
        if used >= width {
            break;
        }
        shown.push(c);
    }
    shown.push('…');
    Cow::Owned(shown)
}

/// Tell where the addresses in a table lead: `rows` are drawn below its header,
/// in columns of these widths.
pub fn find_links<'a>(
    links: &mut Links,
    buffer: &Buffer,
    table: Rect,
    widths: &[u16],
    rows: impl Iterator<Item = &'a Vec<String>>,
) {
    for (line, cells) in table.rows().skip(1).zip(rows) {
        let mut x = line.x;
        for (text, width) in cells.iter().zip(widths) {
            let cell = Rect::new(x, line.y, *width, 1).intersection(line);
            links.find(buffer, cell, text);
            x = x.saturating_add(width + GAP as u16);
        }
    }
}

/// The columns of a table of names and values.
pub const PAIRS: [Constraint; 2] = [Constraint::Percentage(35), Constraint::Fill(1)];

/// The same for a table without a header, which ratatui divides into columns.
pub fn find_links_in_rows<'a>(
    links: &mut Links,
    buffer: &Buffer,
    table: Rect,
    columns: &[Constraint],
    rows: impl Iterator<Item = &'a Vec<String>>,
) {
    for (line, cells) in table.rows().zip(rows) {
        let columns = Layout::horizontal(columns)
            .flex(Flex::Start)
            .spacing(GAP as u16);
        for (text, cell) in cells.iter().zip(columns.split(line).iter()) {
            links.find(buffer, *cell, text);
        }
    }
}

/// The width of the first line, and of the mark that there are more.
fn needed(text: &str) -> usize {
    match text.split_once('\n') {
        Some((line, _)) => needed(line) + 1,
        // Much faster, and tables can have thousands of rows.
        None if text.is_ascii() => text.len(),
        None => data::width(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_is_as_wide_as_its_longest_cell() {
        assert_eq!(wanted("name", ["web", "worker"].into_iter()), 6);
    }

    #[test]
    fn column_without_longer_cells_is_as_wide_as_its_name() {
        assert_eq!(wanted("restarts", ["0"].into_iter()), 8);
        assert_eq!(wanted("restarts", [].into_iter()), 8);
    }

    #[test]
    fn wide_characters_count_as_two() {
        assert_eq!(wanted("x", ["東京", "é"].into_iter()), 4);
    }

    #[test]
    fn long_column_gets_what_short_ones_leave() {
        // 40 wide, with a gap of 1 between columns: 38 to give.
        assert_eq!(share(&[60, 5, 3], 40), [30, 5, 3]);
    }

    #[test]
    fn long_columns_share_evenly() {
        assert_eq!(share(&[60, 4, 50], 40), [17, 4, 17]);
    }

    #[test]
    fn column_that_wants_less_than_its_share_leaves_the_rest() {
        // An even share is 12, or 13 once the column of 10 is served.
        assert_eq!(share(&[60, 10, 50], 38), [13, 10, 13]);
    }

    #[test]
    fn space_that_is_left_is_spread_over_all_columns() {
        assert_eq!(share(&[5, 3], 19), [10, 8]);
    }

    #[test]
    fn no_width_is_lost_to_rounding() {
        assert_eq!(share(&[60, 60, 60], 22), [6, 7, 7]);
        assert_eq!(share(&[2, 2, 2], 12), [4, 3, 3]);
    }

    #[test]
    fn pane_too_small_for_anything_is_survived() {
        assert_eq!(share(&[9, 9, 9], 0), [0, 0, 0]);
        assert_eq!(share(&[], 10), [0; 0]);
    }

    #[test]
    fn text_that_fits_is_unchanged() {
        assert_eq!(cut("web", 3), "web");
        assert_eq!(cut("東京", 4), "東京");
    }

    #[test]
    fn cut_text_ends_in_an_ellipsis() {
        assert_eq!(cut("payment", 5), "paym…");
        assert_eq!(cut("web", 1), "…");
        assert_eq!(cut("web", 0), "");
    }

    #[test]
    fn wide_character_is_never_split() {
        // Three columns fit one of them and the ellipsis; two more do not.
        assert_eq!(cut("東京都", 4), "東…");
    }

    #[test]
    fn lines_after_the_first_are_marked_as_cut() {
        assert_eq!(cut("first\nsecond", 20), "first…");
        assert_eq!(wanted("x", ["first\nsecond"].into_iter()), 6);
    }
}
