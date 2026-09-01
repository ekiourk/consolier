//! Observability plumbing. Events flow through `tracing`; sinks are decided
//! by the binary: a ring buffer for the in-TUI log drawer, a file under
//! `$XDG_STATE_HOME/consolier/` for post-mortems, stderr when headless.
//! NOTHING may write to stdout/stderr while the TUI owns the terminal.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tracing::Level;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

#[derive(Debug, Clone)]
pub struct LogLine {
    /// Seconds since the epoch; the drawer renders HH:MM:SS (UTC).
    pub epoch_secs: u64,
    pub level: Level,
    pub target: String,
    pub message: String,
}

impl LogLine {
    pub fn clock(&self) -> String {
        let s = self.epoch_secs % 86_400;
        format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }
}

/// Bounded in-memory log store shared between the tracing layer and the TUI.
#[derive(Default)]
pub struct LogBuffer {
    lines: Mutex<VecDeque<LogLine>>,
}

const CAP: usize = 2000;

impl LogBuffer {
    pub fn push(&self, line: LogLine) {
        let mut lines = self.lines.lock().expect("log buffer poisoned");
        if lines.len() == CAP {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    pub fn snapshot(&self) -> Vec<LogLine> {
        self.lines
            .lock()
            .expect("log buffer poisoned")
            .iter()
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.lines.lock().expect("log buffer poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A tracing layer feeding the buffer.
pub struct RingLayer(pub Arc<LogBuffer>);

struct MessageVisitor(String);

impl tracing::field::Visit for MessageVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        } else {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(&format!("{}={value:?}", field.name()));
        }
    }
}

impl<S> tracing_subscriber::Layer<S> for RingLayer
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        let epoch_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.0.push(LogLine {
            epoch_secs,
            level: *event.metadata().level(),
            target: event.metadata().target().to_string(),
            message: visitor.0,
        });
    }
}

/// `$XDG_STATE_HOME/consolier/consolier.log` (or `~/.local/state/...`).
pub fn log_file_path() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .map(|base| base.join("consolier/consolier.log"))
}
