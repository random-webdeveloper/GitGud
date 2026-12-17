//! Persisted app state: open tabs and recently used repositories.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct AppState {
    #[serde(default)]
    pub open_tabs: Vec<PathBuf>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    /// light theme instead of dark
    #[serde(default)]
    pub light: bool,
    /// grey "Graphite" colours instead of the default dark ones (not light)
    #[serde(default)]
    pub graphite: bool,
    /// base UI text size in px (12 = default)
    #[serde(default = "default_text_size")]
    pub text_size: f32,
    /// load commit author pictures from Gravatar (sends e-mail hashes there)
    #[serde(default)]
    pub gravatar: bool,
    /// working copy as an entry above the sidebar branches instead of the
    /// first row of the commit graph
    #[serde(default)]
    pub wip_in_sidebar: bool,
    /// window background slightly see-through (blurred where supported)
    #[serde(default = "default_true")]
    pub translucent: bool,
    /// status messages as a snackbar above the status bar instead of
    /// at its right end
    #[serde(default)]
    pub snackbar: bool,
}

fn default_true() -> bool {
    true
}

fn default_text_size() -> f32 {
    12.
}

impl Default for AppState {
    fn default() -> Self {
        Self { open_tabs: Vec::new(), active_tab: 0, recent: Vec::new(), light: false, graphite: false, text_size: default_text_size(), gravatar: false, wip_in_sidebar: false, translucent: true, snackbar: false }
    }
}

fn file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("gitgud").join("state.json"))
}

impl AppState {
    pub fn palette(&self) -> crate::theme::Palette {
        use crate::theme::Palette;
        if self.light {
            Palette::Light
        } else if self.graphite {
            Palette::Graphite
        } else {
            Palette::Dark
        }
    }

    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(f, json);
        }
    }

    pub fn remember(&mut self, path: &PathBuf) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(12);
    }
}
