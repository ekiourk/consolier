pub mod form;
pub mod home;
pub mod run;
pub mod section_run;
#[cfg(test)]
mod snapshot_tests;
pub mod spec;
pub mod view;

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{App, Screen};
use crate::theme;

pub fn render(app: &mut App, frame: &mut Frame) {
    match app.screens.last_mut() {
        Some(Screen::Home(s)) => s.render(frame),
        Some(Screen::View(s)) => s.render(frame),
        Some(Screen::Form(s)) => s.render(frame),
        Some(Screen::Run(s)) => s.render(frame),
        Some(Screen::SectionRun(s)) => s.render(frame),
        Some(Screen::Spec(s)) => s.render(frame),
        None => {}
    }
    if let Some(confirm) = &app.confirm {
        render_confirm(frame, &confirm.message);
    }
    if app.palette.is_some() {
        render_palette(app, frame);
    }
}

fn render_palette(app: &App, frame: &mut Frame) {
    use ratatui::text::{Line, Span};
    let Some(palette) = &app.palette else { return };
    let area = centered(frame.area(), 70, 16);
    frame.render_widget(Clear, area);
    let items = palette.matches(&app.deck);
    let mut lines = vec![Line::from(format!("› {}▌", palette.input))];
    let selected = palette.selected.min(items.len().saturating_sub(1));
    for (i, item) in items.iter().take(12).enumerate() {
        let (glyph, name, section) = match item {
            crate::app::PaletteItem::View { name, section } => ("◨", name, section),
            crate::app::PaletteItem::Procedure {
                name,
                section,
                destructive,
            } => (if *destructive { "⚠" } else { "▸" }, name, section),
        };
        let style = if i == selected {
            theme::selected_style()
        } else {
            ratatui::style::Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} {name}"), style),
            Span::styled(
                format!("  — {section}"),
                Style::default().fg(theme::muted()),
            ),
        ]));
    }
    let block = Block::bordered()
        .title(" jump to (ctrl+p) ")
        .border_style(Style::default().fg(theme::accent()));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_confirm(frame: &mut Frame, message: &str) {
    let area = centered(frame.area(), 60, 5);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(" confirm ")
        .border_style(Style::default().fg(ratatui::style::Color::Red));
    let text = format!("{message}\n\n[y] run    [any other key] cancel");
    frame.render_widget(Paragraph::new(text).block(block).centered(), area);
}

pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(area);
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    area
}

/// Bottom key hint bar.
pub fn hint_bar(frame: &mut Frame, area: Rect, hints: &str) {
    frame.render_widget(
        Paragraph::new(hints).style(Style::default().fg(theme::muted())),
        area,
    );
}
