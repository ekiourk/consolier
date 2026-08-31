use consolier_core::Verdict;
use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Cyan;
pub const MUTED: Color = Color::DarkGray;

pub fn verdict_style(v: Verdict) -> Style {
    let color = match v {
        Verdict::Ok => Color::Green,
        Verdict::Warn => Color::Yellow,
        Verdict::Fail | Verdict::Error => Color::Red,
        Verdict::Skip => MUTED,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

pub fn token_style(token: &str) -> Style {
    let color = match token {
        "ok" => Color::Green,
        "warn" => Color::Yellow,
        "fail" => Color::Red,
        "muted" => MUTED,
        "accent" => ACCENT,
        _ => Color::Reset,
    };
    Style::default().fg(color)
}

pub fn title_style() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn selected_style() -> Style {
    Style::default()
        .bg(Color::Indexed(237))
        .add_modifier(Modifier::BOLD)
}
