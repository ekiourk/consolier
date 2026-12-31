pub mod columns;
#[cfg(test)]
mod confirm_tests;
pub mod form;
#[cfg(test)]
mod headless_only_tests;
pub mod help;
pub mod home;
pub mod json;
pub mod keys;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod link_tests;
pub mod markdown;
pub mod output;
pub mod result;
#[cfg(test)]
mod result_tests;
pub mod run;
#[cfg(test)]
mod run_tests;
pub mod section_run;
#[cfg(test)]
mod snapshot_tests;
pub mod spec;
pub mod tree;
#[cfg(test)]
mod tree_tests;
pub mod view;

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{App, Screen};
use crate::data;
use crate::links::Links;
use crate::theme;

pub fn render(app: &mut App, frame: &mut Frame) {
    let mut links = Links::default();
    match app.screens.last_mut() {
        Some(Screen::Home(s)) => s.render(frame),
        Some(Screen::View(s)) => {
            s.render(frame);
            links = std::mem::take(&mut s.links);
        }
        Some(Screen::Form(s)) => {
            s.render(frame);
            links = std::mem::take(&mut s.links);
        }
        Some(Screen::Run(s, _)) => {
            s.render(frame);
            links = std::mem::take(&mut s.links);
        }
        Some(Screen::SectionRun(s, _)) => s.render(frame),
        Some(Screen::Spec(s)) => s.render(frame),
        Some(Screen::Help(s)) => {
            s.render(frame);
            links = std::mem::take(&mut s.links);
        }
        None => {}
    }
    if let Some(confirm) = &app.confirm {
        render_confirm(frame, &confirm.message);
    }
    if app.palette.is_some() {
        render_palette(app, frame);
    }
    if app.logs_open {
        render_log_drawer(app, frame);
    }
    keys::render(app, frame);
    links.mark(frame.buffer_mut());
}

/// The Quake-style console: the newest logs, over whatever screen is active.
fn render_log_drawer(app: &mut App, frame: &mut Frame) {
    use ratatui::text::{Line, Span};
    let area = frame.area();
    let height = (area.height * 2 / 5).clamp(6, area.height);
    let drawer = Rect::new(
        area.x,
        area.bottom().saturating_sub(height),
        area.width,
        height,
    );
    frame.render_widget(Clear, drawer);

    // tracing orders levels by verbosity: ERROR < WARN < INFO < DEBUG.
    let mut lines = app.logs.snapshot();
    let total = lines.len();
    lines.retain(|l| l.level <= app.logs_min_level);
    let visible = drawer.height.saturating_sub(2) as usize;
    let (start, end) = crate::screens::run::scroll_window(app.logs_scroll, lines.len(), visible);
    if let Some(s) = app.logs_scroll.as_mut() {
        *s = end;
    }
    let body: Vec<Line> = lines[start..end]
        .iter()
        .map(|l| {
            let level_style = match l.level {
                tracing::Level::ERROR => theme::token_style("fail"),
                tracing::Level::WARN => theme::token_style("warn"),
                tracing::Level::INFO => theme::token_style("ok"),
                _ => theme::token_style("muted"),
            };
            Line::from(vec![
                Span::styled(format!("{} ", l.clock()), theme::token_style("muted")),
                Span::styled(format!("{:5} ", l.level), level_style),
                Span::styled(format!("{:8} ", l.target), theme::token_style("accent")),
                Span::raw(data::printable(&l.message)),
            ])
        })
        .collect();
    // A blurred drawer never holds a scroll position: it is a tail.
    if !app.logs_focused {
        app.logs_scroll = None;
    }
    let scrolled = if app.logs_scroll.is_some() {
        " (scrolled)"
    } else {
        ""
    };
    // The buffer's floor is DEBUG; the title always names the level shown so
    // nobody expects to find anything below the floor here.
    let filter = if app.logs_min_level == tracing::Level::DEBUG {
        format!("{} ≥DEBUG", lines.len())
    } else {
        format!("{}/{total} ≥{}", lines.len(), app.logs_min_level)
    };
    let (border, hints) = if app.logs_focused {
        (
            Style::default().fg(theme::accent()),
            "jk scroll, l level, G follow, esc release, F12/q close",
        )
    } else {
        (Style::default().fg(theme::muted()), "F12 focus")
    };
    frame.render_widget(
        Paragraph::new(body).block(
            Block::bordered()
                .border_style(border)
                .title(format!(" logs ({filter}){scrolled} — {hints} ",)),
        ),
        drawer,
    );
}

fn render_palette(app: &App, frame: &mut Frame) {
    use ratatui::text::{Line, Span};
    let Some(palette) = &app.palette else { return };
    let area = centered(frame.area(), 70, 16);
    frame.render_widget(Clear, area);
    let items = palette.matches(&app.deck);
    let mut lines = vec![Line::from(format!("› {}▌", palette.input))];
    let selected = palette.selected.min(items.len().saturating_sub(1));
    // The visible rows follow the selection.
    let rows = 12;
    let first = (selected + 1).saturating_sub(rows);
    for (i, item) in items.iter().enumerate().skip(first).take(rows) {
        let mut note = "";
        let (glyph, name, section) = match item {
            crate::app::PaletteItem::View { name, section } => ("◨", name, section),
            crate::app::PaletteItem::Procedure {
                name,
                section,
                destructive,
                headless_only,
            } => {
                if *headless_only {
                    note = ", headless only";
                }
                (if *destructive { "⚠" } else { "▸" }, name, section)
            }
        };
        let style = if i == selected {
            theme::selected_style()
        } else {
            ratatui::style::Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} {name}"), style),
            Span::styled(
                format!("  — {section}{note}"),
                Style::default().fg(theme::muted()),
            ),
        ]));
    }
    let block = Block::bordered()
        .title(" jump to (ctrl+p) ")
        .title_bottom(match items.len() {
            0 => " no match ".to_string(),
            all => format!(" {} of {all} ", selected + 1),
        })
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
        Paragraph::new(data::printable(hints)).style(Style::default().fg(theme::muted())),
        area,
    );
}
