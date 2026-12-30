use std::collections::HashMap;
use std::sync::OnceLock;

use consolier_core::Verdict;
use ratatui::style::{Color, Modifier, Style};

static OVERRIDES: OnceLock<HashMap<String, Color>> = OnceLock::new();

/// Apply the deck's `theme.palette` token overrides. Call once, before drawing.
pub fn set_theme(palette: &indexmap::IndexMap<String, String>) {
    let map = palette
        .iter()
        .filter_map(|(k, v)| parse_color(v).map(|c| (k.clone(), c)))
        .collect();
    let _ = OVERRIDES.set(map);
}

fn overridden(token: &str) -> Option<Color> {
    OVERRIDES.get().and_then(|m| m.get(token)).copied()
}

fn parse_color(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
        && let Ok(n) = u32::from_str_radix(hex, 16)
    {
        return Some(Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8));
    }
    if let Ok(i) = s.parse::<u8>() {
        return Some(Color::Indexed(i));
    }
    match s.to_lowercase().as_str() {
        "black" => Some(Color::Black),
        "red" => Some(Color::Red),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "blue" => Some(Color::Blue),
        "magenta" => Some(Color::Magenta),
        "cyan" => Some(Color::Cyan),
        "white" => Some(Color::White),
        "gray" | "grey" | "darkgray" | "darkgrey" => Some(Color::DarkGray),
        _ => None,
    }
}

pub fn accent() -> Color {
    overridden("accent").unwrap_or(Color::Cyan)
}

pub fn muted() -> Color {
    overridden("muted").unwrap_or(Color::DarkGray)
}

pub fn verdict_style(v: Verdict) -> Style {
    let (token, fallback) = match v {
        Verdict::Ok => ("ok", Color::Green),
        Verdict::Warn => ("warn", Color::Yellow),
        Verdict::Fail | Verdict::Error => ("fail", Color::Red),
        Verdict::Skip => ("skip", Color::DarkGray),
    };
    Style::default()
        .fg(overridden(token).unwrap_or(fallback))
        .add_modifier(Modifier::BOLD)
}

pub fn token_style(token: &str) -> Style {
    let fallback = match token {
        "ok" => Color::Green,
        "warn" => Color::Yellow,
        "fail" => Color::Red,
        "muted" => Color::DarkGray,
        "accent" => Color::Cyan,
        _ => Color::Reset,
    };
    Style::default().fg(overridden(token).unwrap_or(fallback))
}

pub fn title_style() -> Style {
    Style::default().fg(accent()).add_modifier(Modifier::BOLD)
}

pub fn json_name() -> Style {
    Style::default().fg(accent())
}

pub fn json_text() -> Style {
    Style::default().fg(Color::Green)
}

pub fn json_number() -> Style {
    Style::default().fg(Color::Magenta)
}

/// `true`, `false` and `null`.
pub fn json_word() -> Style {
    Style::default().fg(Color::Blue)
}

/// Swaps the terminal's own text and background colors, which are readable
/// together on a light and on a dark theme.
pub fn selected_style() -> Style {
    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_has_no_colors_of_its_own() {
        // The terminal may be light or dark, and consolier cannot tell: a
        // fixed background is unreadable with the text of one of the two.
        let style = selected_style();
        assert_eq!((style.fg, style.bg), (None, None));
    }

    #[test]
    fn selection_stands_out() {
        assert!(selected_style().add_modifier.contains(Modifier::REVERSED));
    }
}
