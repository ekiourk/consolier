pub mod form;
pub mod home;
pub mod run;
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
        None => {}
    }
    if let Some(confirm) = &app.confirm {
        render_confirm(frame, &confirm.message);
    }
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
        Paragraph::new(hints).style(Style::default().fg(theme::MUTED)),
        area,
    );
}
