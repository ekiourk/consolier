use std::sync::Arc;
use std::time::{Duration, Instant};

use consolier_core::obs::LogBuffer;
use consolier_core::{
    Redactor, Registry, Report, RunEvent, RunOptions, SectionEvent, SectionOptions, SectionReport,
};
use consolier_spec::{Deck, Procedure, Refresh, View};
use indexmap::IndexMap;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::Value;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::screens::form::FormScreen;
use crate::screens::help::HelpScreen;
use crate::screens::home::HomeScreen;
use crate::screens::run::RunScreen;
use crate::screens::section_run::SectionRunScreen;
use crate::screens::spec::{KonamiDetector, SpecScreen};
use crate::screens::view::ViewScreen;

/// Anything arriving from outside the render loop.
pub enum AppEvent {
    Snapshot {
        view: String,
        data: IndexMap<String, Value>,
    },
    Run(RunId, RunEvent),
    RunDone(RunId, Box<Report>),
    Section(RunId, SectionEvent),
    SectionDone(RunId, Box<SectionReport>),
    Choices {
        procedure: String,
        param: String,
        outcome: Result<Vec<String>, String>,
    },
}

/// Tells apart the runs started in this session.
pub type RunId = u64;

/// Ties a run to its screen: closing the screen drops this, which cancels
/// the run.
pub struct ActiveRun {
    id: RunId,
    _cancel_on_drop: DropGuard,
}

pub enum Screen {
    Home(HomeScreen),
    View(Box<ViewScreen>),
    Form(FormScreen),
    Run(RunScreen, ActiveRun),
    SectionRun(SectionRunScreen, ActiveRun),
    Spec(SpecScreen),
    Help(HelpScreen),
}

/// Fuzzy jump-anywhere overlay (ctrl+p or `/` on home).
pub struct Palette {
    pub input: String,
    pub selected: usize,
}

#[derive(Clone)]
pub enum PaletteItem {
    View {
        name: String,
        section: String,
    },
    Procedure {
        name: String,
        section: String,
        destructive: bool,
        headless_only: bool,
    },
}

impl Palette {
    pub fn matches(&self, deck: &Deck) -> Vec<PaletteItem> {
        let needle = self.input.to_lowercase();
        let mut out = Vec::new();
        for ls in &deck.sections {
            let section = ls.section.section.clone();
            for v in &ls.section.views {
                out.push(PaletteItem::View {
                    name: v.name.clone(),
                    section: section.clone(),
                });
            }
            for p in &ls.section.procedures {
                out.push(PaletteItem::Procedure {
                    name: p.name.clone(),
                    section: section.clone(),
                    destructive: p.destructive,
                    headless_only: p.headless_only,
                });
            }
        }
        // Last, so they do not push out what the menu offers.
        out.sort_by_key(|i| {
            matches!(
                i,
                PaletteItem::Procedure {
                    headless_only: true,
                    ..
                }
            )
        });
        if needle.is_empty() {
            return out;
        }
        out.retain(|i| {
            let (PaletteItem::View { name, section }
            | PaletteItem::Procedure { name, section, .. }) = i;
            let hay = format!("{section}/{name}").to_lowercase();
            // Every input char must appear in order (cheap fuzzy).
            let mut rest = hay.chars();
            let mut wanted = needle.chars().filter(|c| !c.is_whitespace());
            wanted.all(|c| rest.any(|h| h == c))
        });
        out
    }
}

/// A modal confirm for runs that need one.
pub struct Confirm {
    pub message: String,
    pub procedure: String,
    pub params: Value,
}

pub struct App {
    pub deck: Arc<Deck>,
    pub profile: Arc<Value>,
    pub registry: Registry,
    pub redact: Redactor,
    pub screens: Vec<Screen>,
    pub confirm: Option<Confirm>,
    pub palette: Option<Palette>,
    /// How far the window with the keys is scrolled, if it is open.
    pub keys_window: Option<u16>,
    pub konami: KonamiDetector,
    pub logs: Arc<LogBuffer>,
    pub logs_open: bool,
    /// Focus: modal overlays (palette, confirm) always take keys; the drawer
    /// is a COMPANION pane — visible and focused are separate states, so the
    /// operator can watch logs while driving the screen underneath.
    pub logs_focused: bool,
    pub logs_scroll: Option<usize>,
    /// Minimum level the drawer shows (DEBUG = everything in the buffer).
    pub logs_min_level: tracing::Level,
    pub events_tx: tokio::sync::mpsc::UnboundedSender<AppEvent>,
    /// The id of the run started last.
    pub last_run: RunId,
    pub quit: bool,
}

impl App {
    /// The app on its home screen.
    pub fn new(
        deck: Deck,
        profile: Value,
        registry: Registry,
        redact: Redactor,
        logs: Arc<LogBuffer>,
        events_tx: tokio::sync::mpsc::UnboundedSender<AppEvent>,
    ) -> Self {
        let home = Screen::Home(HomeScreen::new(&deck));
        App {
            deck: Arc::new(deck),
            profile: Arc::new(profile),
            registry,
            redact,
            screens: vec![home],
            confirm: None,
            palette: None,
            keys_window: None,
            konami: KonamiDetector::default(),
            logs,
            logs_open: false,
            logs_focused: false,
            logs_scroll: None,
            logs_min_level: tracing::Level::DEBUG,
            events_tx,
            last_run: 0,
            quit: false,
        }
    }

    pub fn find_view(&self, name: &str) -> Option<&View> {
        self.deck
            .sections
            .iter()
            .flat_map(|s| &s.section.views)
            .find(|v| v.name == name)
    }
    pub fn find_procedure(&self, name: &str) -> Option<&Procedure> {
        self.deck
            .sections
            .iter()
            .flat_map(|s| &s.section.procedures)
            .find(|p| p.name == name)
    }

    pub fn open_view(&mut self, name: &str) {
        tracing::debug!(target: "ui", view = %name, "open view");
        if let Some(view) = self.find_view(name) {
            let screen = Box::new(ViewScreen::new(view.clone(), &self.redact));
            self.request_snapshot(&screen.view);
            self.screens.push(Screen::View(screen));
        }
    }

    /// With `confirm`, it asks before it runs even if it is not destructive.
    pub fn open_form(
        &mut self,
        procedure: &str,
        prefill: &IndexMap<String, String>,
        confirm: bool,
    ) {
        let Some(p) = self.find_procedure(procedure) else {
            return;
        };
        tracing::debug!(target: "ui", procedure = %p.name, params = p.params.len(), "open form");
        // The form exists to collect and review params; with none to collect,
        // run straight away (the confirm dialog still comes first if needed).
        if p.params.is_empty() {
            let name = p.name.clone();
            self.request_run(name, serde_json::json!({}), confirm);
            return;
        }
        let p = p.clone();
        self.screens.push(Screen::Form(FormScreen::new(
            p.clone(),
            prefill,
            &self.redact,
            confirm,
        )));
        // Fire the live-choices fetches; results land as AppEvent::Choices.
        for param in &p.params {
            let Some(call) = param.choices_from.clone() else {
                continue;
            };
            let procedure = p.name.clone();
            let param = param.name.clone();
            let deck = self.deck.clone();
            let profile = self.profile.clone();
            let registry = self.registry.clone();
            let redact = self.redact.clone();
            let tx = self.events_tx.clone();
            tokio::spawn(async move {
                let outcome =
                    consolier_core::fetch_choices(&registry, &deck, &call, &profile, &redact).await;
                let _ = tx.send(AppEvent::Choices {
                    procedure,
                    param,
                    outcome,
                });
            });
        }
    }

    /// Run now, or arm the confirm modal first: for a destructive procedure,
    /// and with `confirm`.
    pub fn request_run(&mut self, procedure: String, params: Value, confirm: bool) {
        let Some(p) = self.find_procedure(&procedure) else {
            return;
        };
        if !p.destructive && !confirm {
            self.run_now(&procedure, params);
            return;
        }
        let what = if p.destructive {
            "destructive procedure "
        } else {
            ""
        };
        tracing::debug!(target: "ui", procedure = %procedure, destructive = p.destructive, "confirm armed");
        self.confirm = Some(Confirm {
            message: format!("Run {what}{procedure}?"),
            procedure,
            params,
        });
    }

    fn run_now(&mut self, procedure: &str, params: Value) {
        let Some(p) = self.find_procedure(procedure).cloned() else {
            return;
        };
        let (run, cancel) = self.new_run();
        let id = run.id;
        let redact = self.redact.clone().with_secret_params(&p, &params);
        let screen = RunScreen::new(&p, params.clone(), &redact);
        self.screens.push(Screen::Run(screen, run));

        let (run_tx, mut run_rx) = tokio::sync::mpsc::unbounded_channel();
        let app_tx = self.events_tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = run_rx.recv().await {
                let _ = app_tx.send(AppEvent::Run(id, ev));
            }
        });

        let deck = self.deck.clone();
        let profile = self.profile.clone();
        let registry = self.registry.clone();
        let redact = self.redact.clone();
        let app_tx = self.events_tx.clone();
        tokio::spawn(async move {
            let report = consolier_core::run_procedure(
                &registry,
                &deck,
                &p,
                RunOptions {
                    profile: (*profile).clone(),
                    params,
                    events: Some(run_tx),
                    cancel,
                    redact,
                },
            )
            .await;
            let _ = app_tx.send(AppEvent::RunDone(id, Box::new(report)));
        });
    }

    pub(crate) fn new_run(&mut self) -> (ActiveRun, CancellationToken) {
        self.last_run += 1;
        let cancel = CancellationToken::new();
        let run = ActiveRun {
            id: self.last_run,
            _cancel_on_drop: cancel.clone().drop_guard(),
        };
        (run, cancel)
    }

    /// The screen of this run, wherever it is in the stack; `None` once closed.
    fn run_screen(&mut self, id: RunId) -> Option<&mut RunScreen> {
        self.screens.iter_mut().find_map(|s| match s {
            Screen::Run(screen, run) if run.id == id => Some(screen),
            _ => None,
        })
    }

    fn section_run_screen(&mut self, id: RunId) -> Option<&mut SectionRunScreen> {
        self.screens.iter_mut().find_map(|s| match s {
            Screen::SectionRun(screen, run) if run.id == id => Some(screen),
            _ => None,
        })
    }

    pub fn request_run_section(&mut self, section: String) {
        let procedures: Vec<String> = self
            .deck
            .sections
            .iter()
            .filter(|ls| ls.section.section == section)
            .flat_map(|ls| ls.section.procedures.iter().map(|p| p.name.clone()))
            .collect();
        if procedures.is_empty() {
            return;
        }
        let (run, cancel) = self.new_run();
        let id = run.id;
        let screen = SectionRunScreen::new(section.clone(), procedures);
        self.screens.push(Screen::SectionRun(screen, run));

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let app_tx = self.events_tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                let _ = app_tx.send(AppEvent::Section(id, ev));
            }
        });

        let deck = self.deck.clone();
        let profile = self.profile.clone();
        let registry = self.registry.clone();
        let redact = self.redact.clone();
        let app_tx = self.events_tx.clone();
        tokio::spawn(async move {
            let report = consolier_core::run_section(
                &registry,
                &deck,
                &section,
                SectionOptions {
                    profile: (*profile).clone(),
                    include_destructive: false,
                    events: Some(tx),
                    cancel,
                    redact,
                },
            )
            .await;
            let _ = app_tx.send(AppEvent::SectionDone(id, Box::new(report)));
        });
    }

    pub fn request_snapshot(&self, view: &View) {
        let view = view.clone();
        let deck = self.deck.clone();
        let profile = self.profile.clone();
        let registry = self.registry.clone();
        let redact = self.redact.clone();
        let tx = self.events_tx.clone();
        tokio::spawn(async move {
            // Raw values for the TUI: logic (status asserts, highlighting,
            // $selected) and row-action prefills need the real data; the
            // view screen masks at draw time. (Headless `view` redacts.)
            let data =
                consolier_core::snapshot_view_raw(&registry, &deck, &view, &profile, &redact).await;
            let _ = tx.send(AppEvent::Snapshot {
                view: view.name.clone(),
                data,
            });
        });
    }

    fn on_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Snapshot { view, data } => {
                for s in self.screens.iter_mut() {
                    if let Screen::View(vs) = s
                        && vs.view.name == view
                    {
                        vs.set_snapshot(data.clone());
                    }
                }
            }
            AppEvent::Run(id, ev) => {
                if let Some(screen) = self.run_screen(id) {
                    screen.on_run_event(ev);
                }
            }
            AppEvent::RunDone(id, report) => {
                if let Some(screen) = self.run_screen(id) {
                    screen.on_done(*report);
                }
            }
            AppEvent::Section(id, ev) => {
                if let Some(screen) = self.section_run_screen(id) {
                    screen.on_event(ev);
                }
            }
            AppEvent::SectionDone(id, report) => {
                if let Some(screen) = self.section_run_screen(id) {
                    screen.on_done(*report);
                }
            }
            AppEvent::Choices {
                procedure,
                param,
                outcome,
            } => {
                for s in self.screens.iter_mut() {
                    if let Screen::Form(fs) = s
                        && fs.procedure_name() == procedure
                    {
                        fs.set_choices(&param, outcome.clone());
                    }
                }
            }
        }
    }

    /// Whether the current screen takes what is typed as text.
    pub(crate) fn is_typing(&self) -> bool {
        match self.screens.last() {
            Some(Screen::Form(_)) => true,
            Some(Screen::View(v)) => v.is_typing(),
            _ => false,
        }
    }

    pub(crate) fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        // The window with the keys takes all of them, so that trying one out
        // does not run anything.
        if let Some(scroll) = self.keys_window {
            self.konami = Default::default();
            self.keys_window = match key.code {
                KeyCode::Esc | KeyCode::Char('q') => None,
                KeyCode::Char('?') | KeyCode::F(1) => {
                    tracing::debug!(target: "ui", "open help");
                    self.screens.push(Screen::Help(HelpScreen::new()));
                    None
                }
                KeyCode::Down | KeyCode::Char('j') => Some(scroll.saturating_add(1)),
                KeyCode::Up | KeyCode::Char('k') => Some(scroll.saturating_sub(1)),
                KeyCode::Home | KeyCode::Char('g') => Some(0),
                KeyCode::End | KeyCode::Char('G') => Some(u16::MAX),
                _ => Some(scroll),
            };
            return;
        }
        // F12 drives the drawer's visibility AND focus (the VS Code
        // terminal-panel model): hidden -> open+focused; focused -> closed;
        // open-but-blurred -> refocused. esc while focused releases focus and
        // KEEPS the drawer open, so logs tail along while the screen
        // underneath takes every key again.
        if key.code == KeyCode::F(12) {
            match (self.logs_open, self.logs_focused) {
                (false, _) => {
                    self.logs_open = true;
                    self.logs_focused = true;
                }
                (true, true) => {
                    self.logs_open = false;
                    self.logs_focused = false;
                }
                (true, false) => self.logs_focused = true,
            }
            self.logs_scroll = None;
            return;
        }
        if self.logs_open && self.logs_focused {
            match key.code {
                KeyCode::Esc => self.logs_focused = false,
                KeyCode::Char('q') => {
                    self.logs_open = false;
                    self.logs_focused = false;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    let cur = self.logs_scroll.unwrap_or(self.logs.len());
                    self.logs_scroll = Some(cur.saturating_sub(1));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let next = self.logs_scroll.unwrap_or(self.logs.len()) + 1;
                    self.logs_scroll = (next < self.logs.len()).then_some(next);
                }
                KeyCode::End | KeyCode::Char('G') => self.logs_scroll = None,
                KeyCode::Char('l') => {
                    use tracing::Level;
                    self.logs_min_level = match self.logs_min_level {
                        Level::DEBUG | Level::TRACE => Level::INFO,
                        Level::INFO => Level::WARN,
                        Level::WARN => Level::ERROR,
                        Level::ERROR => Level::DEBUG,
                    };
                    self.logs_scroll = None;
                }
                _ => {}
            }
            return;
        }
        // `?` shows the keys (F1 works too, in terminals that pass it
        // through). `?` stays typeable wherever text input is live: forms,
        // the palette, a view's filter line.
        // These take every key.
        let asking = self.palette.is_some() || self.confirm.is_some();
        let help_key =
            key.code == KeyCode::F(1) || (key.code == KeyCode::Char('?') && !self.is_typing());
        if help_key && !asking && !matches!(self.screens.last(), Some(Screen::Help(_))) {
            self.keys_window = Some(0);
            return;
        }
        // The easter egg watches every key, everywhere, without consuming any.
        if self.konami.feed(key.code) && !matches!(self.screens.last(), Some(Screen::Spec(_))) {
            tracing::info!(target: "ui", "🥚 the spec viewer has been found");
            self.screens.push(Screen::Spec(SpecScreen::new(&self.deck)));
            return;
        }
        // Palette eats keys while open.
        if let Some(palette) = &mut self.palette {
            match key.code {
                KeyCode::Esc => self.palette = None,
                KeyCode::Backspace => {
                    palette.input.pop();
                    palette.selected = 0;
                }
                KeyCode::Down => {
                    let last = palette.matches(&self.deck).len().saturating_sub(1);
                    palette.selected = (palette.selected + 1).min(last);
                }
                KeyCode::Up => palette.selected = palette.selected.saturating_sub(1),
                KeyCode::Enter => {
                    let items = palette.matches(&self.deck);
                    let choice = items
                        .get(palette.selected.min(items.len().saturating_sub(1)))
                        .cloned();
                    self.palette = None;
                    match choice {
                        Some(PaletteItem::View { name, .. }) => self.open_view(&name),
                        Some(PaletteItem::Procedure { name, .. }) => {
                            self.open_form(&name, &Default::default(), false)
                        }
                        None => {}
                    }
                }
                KeyCode::Char(c) => {
                    palette.input.push(c);
                    palette.selected = 0;
                }
                _ => {}
            }
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
            self.palette = Some(Palette {
                input: String::new(),
                selected: 0,
            });
            return;
        }
        if let Some(confirm) = self.confirm.take() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.run_now(&confirm.procedure, confirm.params);
                }
                _ => {}
            }
            return;
        }

        // Screen-local handling; screens return a Nav describing what to do next.
        let nav = match self.screens.last_mut() {
            Some(Screen::Home(s)) => s.on_key(key),
            Some(Screen::View(s)) => s.on_key(key),
            Some(Screen::Form(s)) => s.on_key(key),
            Some(Screen::Run(s, _)) => s.on_key(key),
            Some(Screen::SectionRun(s, _)) => s.on_key(key),
            Some(Screen::Spec(s)) => s.on_key(key),
            Some(Screen::Help(s)) => s.on_key(key),
            None => Nav::Quit,
        };
        self.apply(nav);
    }

    fn apply(&mut self, nav: Nav) {
        match nav {
            Nav::None => {}
            Nav::Quit => self.quit = true,
            Nav::Back => {
                tracing::debug!(target: "ui", depth = self.screens.len(), "back");
                // A finished run returns past its form, not into it.
                let pop_form_too =
                    matches!(self.screens.last(), Some(Screen::Run(rs, _)) if rs.finished());
                // Closing a run's screen also cancels the run.
                self.screens.pop();
                if pop_form_too && matches!(self.screens.last(), Some(Screen::Form(_))) {
                    self.screens.pop();
                }
                if self.screens.is_empty() {
                    self.quit = true;
                }
            }
            Nav::OpenView(name) => self.open_view(&name),
            Nav::OpenForm {
                procedure,
                prefill,
                confirm,
            } => self.open_form(&procedure, &prefill, confirm),
            Nav::Run {
                procedure,
                params,
                confirm,
            } => self.request_run(procedure, params, confirm),
            Nav::RunSection(section) => self.request_run_section(section),
            Nav::OpenPalette => {
                self.palette = Some(Palette {
                    input: String::new(),
                    selected: 0,
                });
            }
            Nav::Refresh => {
                if let Some(Screen::View(vs)) = self.screens.last() {
                    self.request_snapshot(&vs.view.clone());
                }
            }
        }
    }

    fn on_tick(&mut self) {
        // Auto-refresh the visible view when due.
        if let Some(Screen::View(vs)) = self.screens.last_mut()
            && let Refresh::Every(every) = vs.view.refresh
            && vs.refresh_due(every.0)
        {
            let view = vs.view.clone();
            self.request_snapshot(&view);
        }
    }
}

/// What a screen asks the app to do after a key.
pub enum Nav {
    None,
    Quit,
    Back,
    OpenView(String),
    OpenForm {
        procedure: String,
        prefill: IndexMap<String, String>,
        confirm: bool,
    },
    Run {
        procedure: String,
        params: Value,
        confirm: bool,
    },
    RunSection(String),
    OpenPalette,
    Refresh,
}

pub async fn run_tui(
    deck: Deck,
    profile: Value,
    registry: Registry,
    redact: Redactor,
    logs: Arc<LogBuffer>,
) -> anyhow::Result<()> {
    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();
    if let Some(theme) = &deck.meta.theme {
        crate::theme::set_theme(&theme.palette);
    }
    let mut app = App::new(deck, profile, registry, redact, logs, events_tx);

    // Input runs on a plain thread; keys arrive as messages.
    let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    std::thread::spawn(move || {
        loop {
            if ratatui::crossterm::event::poll(Duration::from_millis(100)).unwrap_or(false) {
                match ratatui::crossterm::event::read() {
                    Ok(ev) => {
                        if input_tx.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });

    let mut terminal = ratatui::init();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let started = Instant::now();
    let result = loop {
        if let Err(e) = terminal.draw(|frame| crate::screens::render(&mut app, frame)) {
            break Err(e.into());
        }
        tokio::select! {
            ev = input_rx.recv() => match ev {
                Some(Event::Key(key)) => app.on_key(key),
                Some(_) => {}
                None => break Ok(()),
            },
            ev = events_rx.recv() => if let Some(ev) = ev {
                if let AppEvent::RunDone(_, report) = &ev {
                    let _ = consolier_core::save_history(report);
                }
                app.on_event(ev);
            },
            _ = tick.tick() => app.on_tick(),
        }
        if app.quit {
            break Ok(());
        }
    };
    ratatui::restore();
    let _ = started;
    result
}

#[cfg(test)]
mod tests {
    use consolier_core::{CallCtx, Connector, ConnectorError};
    use serde_json::json;

    use super::*;

    /// Every call runs until it is cancelled or the test lets it finish.
    struct Blocked(Arc<tokio::sync::Notify>);

    #[async_trait::async_trait]
    impl Connector for Blocked {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
            tokio::select! {
                _ = ctx.cancel.cancelled() => Err(ConnectorError::Cancelled),
                _ = self.0.notified() => Ok(json!({"success": true})),
            }
        }
    }

    struct Tui {
        app: App,
        events: tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
        finish_call: Arc<tokio::sync::Notify>,
    }

    /// A deck with the section `S` and its procedures `first` and `second`.
    fn tui() -> Tui {
        let section = json!({"section": "S", "procedures": [
            {"name": "first", "steps": [{"exec": {"cmd": ["a"]}}]},
            {"name": "second", "steps": [{"exec": {"cmd": ["b"]}}]},
        ]});
        let deck = Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
            sections: vec![consolier_spec::LoadedSection {
                file: "s.yaml".into(),
                section: serde_json::from_value(section).unwrap(),
            }],
        };
        let finish_call = Arc::new(tokio::sync::Notify::new());
        let mut registry = Registry::default();
        registry.register(Arc::new(Blocked(finish_call.clone())));
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let app = App::new(
            deck,
            json!({}),
            registry,
            Redactor::default(),
            Default::default(),
            tx,
        );
        Tui {
            app,
            events,
            finish_call,
        }
    }

    impl Tui {
        fn run(&mut self, procedure: &str) {
            self.app.open_form(procedure, &Default::default(), false);
        }

        fn press(&mut self, code: KeyCode) {
            self.app.on_key(KeyEvent::from(code));
        }

        /// Deliver events up to and including the end of the next run.
        async fn next_run_ends(&mut self) {
            let deliver = async {
                loop {
                    let ev = self.events.recv().await.unwrap();
                    let ended =
                        matches!(ev, AppEvent::RunDone { .. } | AppEvent::SectionDone { .. });
                    self.app.on_event(ev);
                    if ended {
                        return;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(5), deliver)
                .await
                .expect("no run ended");
        }

        fn top_run_finished(&self) -> bool {
            match self.app.screens.last() {
                Some(Screen::Run(screen, _)) => screen.finished(),
                _ => panic!("the top screen is not a run"),
            }
        }
    }

    #[tokio::test]
    async fn a_cancelled_run_does_not_finish_the_next_one() {
        let mut tui = tui();
        tui.run("first");
        tui.press(KeyCode::Esc);
        tui.run("second");
        tui.next_run_ends().await;
        assert!(!tui.top_run_finished());
    }

    #[tokio::test]
    async fn a_run_started_after_a_cancelled_one_can_be_cancelled() {
        let mut tui = tui();
        tui.run("first");
        tui.press(KeyCode::Esc);
        tui.run("second");
        tui.next_run_ends().await;
        tui.press(KeyCode::Esc);
        tui.next_run_ends().await;
    }

    #[tokio::test]
    async fn a_section_run_started_after_a_cancelled_one_can_be_cancelled() {
        let mut tui = tui();
        tui.app.request_run_section("S".into());
        tui.press(KeyCode::Esc);
        tui.app.request_run_section("S".into());
        tui.next_run_ends().await;
        tui.press(KeyCode::Esc);
        tui.next_run_ends().await;
    }

    #[tokio::test]
    async fn a_run_opened_on_top_of_another_leaves_both_cancellable() {
        let mut tui = tui();
        tui.run("first");
        tui.run("second");
        tui.press(KeyCode::Esc);
        tui.next_run_ends().await;
        tui.press(KeyCode::Esc);
        tui.next_run_ends().await;
    }

    #[tokio::test]
    async fn a_run_that_ends_while_help_is_open_shows_its_result() {
        let mut tui = tui();
        tui.run("first");
        // The keys, then the manual.
        tui.press(KeyCode::Char('?'));
        tui.press(KeyCode::Char('?'));
        tui.finish_call.notify_one();
        tui.next_run_ends().await;
        tui.press(KeyCode::Char('?'));
        assert!(tui.top_run_finished());
    }
}
