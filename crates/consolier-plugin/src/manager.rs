use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::host::{HostError, PluginHandle};

/// `~/.local/share/consolier/plugins` (or `$XDG_DATA_HOME/...`).
pub fn plugin_data_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|base| base.join("consolier/plugins"))
}

fn approval_file() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|base| base.join("consolier/permissions.toml"))
}

/// Plugins the user has approved (a `name = "allow"` line per plugin).
pub fn approved_plugins() -> Vec<String> {
    let Some(path) = approval_file() else {
        return vec![];
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    text.lines()
        .filter_map(|l| {
            let (name, value) = l.split_once('=')?;
            (value.trim().trim_matches('"') == "allow").then(|| name.trim().to_string())
        })
        .collect()
}

pub fn approve_plugin(name: &str) -> std::io::Result<PathBuf> {
    let path = approval_file().ok_or_else(|| std::io::Error::other("no HOME"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut lines: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != name))
        .map(String::from)
        .collect();
    lines.push(format!("{name} = \"allow\""));
    std::fs::write(&path, lines.join("\n") + "\n")?;
    Ok(path)
}

/// Finds plugin binaries and keeps their processes alive for the session.
#[derive(Default)]
pub struct PluginManager {
    live: Mutex<HashMap<String, Arc<PluginHandle>>>,
    /// Applied to plugin stderr before it becomes log events.
    redact: consolier_core::Redactor,
}

impl PluginManager {
    pub fn new(redact: consolier_core::Redactor) -> Self {
        PluginManager {
            live: Mutex::new(HashMap::new()),
            redact,
        }
    }
}

impl PluginManager {
    /// Search order: installed dir (`<data>/plugins/<name>/current/`), then $PATH.
    pub fn find_binary(name: &str) -> Option<PathBuf> {
        let file = format!("consolier-plugin-{name}");
        if let Some(dir) = plugin_data_dir() {
            let installed = dir.join(name).join("current").join(&file);
            if installed.is_file() {
                return Some(installed);
            }
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|d| d.join(&file))
            .find(|p| p.is_file())
    }

    pub async fn get(&self, name: &str) -> Result<Arc<PluginHandle>, HostError> {
        let mut live = self.live.lock().await;
        if let Some(handle) = live.get(name) {
            if !handle.is_gone() {
                return Ok(handle.clone());
            }
            tracing::warn!(target: "plugin", plugin = %name, "exited; starting it again");
            live.remove(name);
        }
        let binary = Self::find_binary(name).ok_or_else(|| {
            HostError::Failed(format!(
                "plugin {name:?} is not installed (looked for consolier-plugin-{name} in the plugin dir and $PATH); \
                 install it with `consolier plugin install {name}`"
            ))
        })?;
        let handle = Arc::new(PluginHandle::spawn(name, &binary, self.redact.clone()).await?);
        live.insert(name.to_string(), handle.clone());
        Ok(handle)
    }

    /// Test seam: seed a live handle so router tests need no PATH lookup
    /// (mutating PATH from a test is not possible without unsafe code).
    #[cfg(test)]
    pub(crate) async fn insert_live(&self, name: String, handle: Arc<PluginHandle>) {
        self.live.lock().await.insert(name, handle);
    }

    /// Test seam: keeps `get` waiting, as a slow plugin start does.
    #[cfg(test)]
    pub(crate) async fn lock_live(
        &self,
    ) -> tokio::sync::MutexGuard<'_, HashMap<String, Arc<PluginHandle>>> {
        self.live.lock().await
    }
}
