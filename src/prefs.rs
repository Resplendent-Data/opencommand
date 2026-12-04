//! Persistent user preferences for OpenCommand (saved window drag position, etc.).
//!
//! Stored in `~/Library/Application Support/OpenCommand/prefs.json`.
//! All saves run off the UI thread using atomic rename writes.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// Last logical `(x, y)` desktop coordinate the user dragged the panel to.
    /// `None` means always center on screen.
    pub window_position: Option<(f64, f64)>,
}

impl Prefs {
    /// Loads saved preferences, migrating from legacy `Lumen/prefs.json` if present.
    pub fn load() -> Self {
        let bytes = prefs_path()
            .and_then(|p| fs::read(p).ok())
            .or_else(|| legacy_prefs_path().and_then(|p| fs::read(p).ok()));
        let Some(bytes) = bytes else {
            return Self::default();
        };
        let mut prefs: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        if let Some((x, y)) = prefs.window_position
            && (!x.is_finite() || !y.is_finite())
        {
            prefs.window_position = None;
        }
        prefs
    }

    /// Spawns a background thread to atomically persist `self`.
    pub fn save_async(&self) {
        let snapshot = self.clone();
        std::thread::spawn(move || {
            snapshot.save_blocking();
        });
    }

    fn save_blocking(&self) {
        let Some(path) = prefs_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_vec_pretty(self) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

fn prefs_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("OpenCommand")
            .join("prefs.json"),
    )
}

fn legacy_prefs_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Lumen")
            .join("prefs.json"),
    )
}
