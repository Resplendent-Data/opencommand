//! Persistent user preferences for OpenCommand (display-relative window placement).
//!
//! Positions are stored as normalized fractions `(rx, ry) ∈ [0.0, 1.0]` within a display's usable
//! work area (`NSScreen.visibleFrame`), both per hardware display and as a shared fallback. That
//! keeps OpenCommand in the exact same relative spot when switching or unplugging monitors and
//! makes off-screen or corner-clamped placement mathematically impossible.
//!
//! Stored in `~/Library/Application Support/OpenCommand/prefs.json`.
//! All saves run off the UI thread using atomic rename writes.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Normalized `(rx, ry) ∈ [0.0, 1.0]` placement within a display's usable work area.
/// `(0.5, 0.5)` is dead center; `(0.0, 0.0)` is top-left; `(1.0, 1.0)` is bottom-right.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelativePosition {
    pub rx: f64,
    pub ry: f64,
}

impl RelativePosition {
    pub const CENTER: Self = Self { rx: 0.5, ry: 0.5 };

    pub fn new(rx: f64, ry: f64) -> Option<Self> {
        if !rx.is_finite() || !ry.is_finite() {
            return None;
        }
        Some(Self { rx: rx.clamp(0.0, 1.0), ry: ry.clamp(0.0, 1.0) })
    }

    /// Converts a top-left logical position inside `work_area` into normalized `[0.0, 1.0]` ratios.
    pub fn from_logical_in_work_area(
        pos: (f64, f64),
        work_area: ((f64, f64), (f32, f32)),
        panel_size: (f32, f32),
    ) -> Self {
        let ((wx, wy), (ww, wh)) = work_area;
        let slack_x = (f64::from(ww) - f64::from(panel_size.0)).max(0.0);
        let slack_y = (f64::from(wh) - f64::from(panel_size.1)).max(0.0);
        let rx = if slack_x > 1.0 { ((pos.0 - wx) / slack_x).clamp(0.0, 1.0) } else { 0.5 };
        let ry = if slack_y > 1.0 { ((pos.1 - wy) / slack_y).clamp(0.0, 1.0) } else { 0.5 };
        Self { rx, ry }
    }

    /// Maps normalized `[0.0, 1.0]` ratios into clamped top-left logical coordinates strictly
    /// inside `work_area`.
    pub fn to_logical_in_work_area(
        self,
        work_area: ((f64, f64), (f32, f32)),
        panel_size: (f32, f32),
    ) -> (f64, f64) {
        let ((wx, wy), (ww, wh)) = work_area;
        let slack_x = (f64::from(ww) - f64::from(panel_size.0)).max(0.0);
        let slack_y = (f64::from(wh) - f64::from(panel_size.1)).max(0.0);
        let rx = if self.rx.is_finite() { self.rx.clamp(0.0, 1.0) } else { 0.5 };
        let ry = if self.ry.is_finite() { self.ry.clamp(0.0, 1.0) } else { 0.5 };
        let x = (wx + rx * slack_x).round();
        let y = (wy + ry * slack_y).round();
        (x, y)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// Most recent dragged relative position, used on any display without a dedicated override.
    /// `None` means dead center `(0.5, 0.5)`.
    #[serde(default)]
    pub default_position: Option<RelativePosition>,
    /// Per-display memorized relative position keyed by stable hardware display ID.
    #[serde(default)]
    pub per_display: HashMap<String, RelativePosition>,
}

impl Prefs {
    /// Loads saved preferences (cleanly ignoring legacy raw absolute `window_position` entries
    /// that broke across display unplug/replug).
    pub fn load() -> Self {
        let bytes = prefs_path()
            .and_then(|p| fs::read(p).ok())
            .or_else(|| legacy_prefs_path().and_then(|p| fs::read(p).ok()));
        let Some(bytes) = bytes else {
            return Self::default();
        };
        let mut prefs: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        prefs.default_position = prefs
            .default_position
            .and_then(|p| RelativePosition::new(p.rx, p.ry));
        prefs.per_display = prefs
            .per_display
            .into_iter()
            .filter_map(|(k, p)| RelativePosition::new(p.rx, p.ry).map(|clean| (k, clean)))
            .collect();
        prefs
    }

    /// Resolves the target relative position for `display_key`:
    /// per-display memorized spot -> shared relative fallback -> dead center `(0.5, 0.5)`.
    pub fn position_for_display(&self, display_key: Option<&str>) -> RelativePosition {
        if let Some(key) = display_key
            && let Some(&pos) = self.per_display.get(key)
        {
            return pos;
        }
        self.default_position.unwrap_or(RelativePosition::CENTER)
    }

    /// Saves a dragged relative position for `display_key` and updates the shared fallback so
    /// unplugging a monitor keeps OpenCommand in the exact same relative spot on the new screen.
    pub fn set_display_position(&mut self, display_key: Option<&str>, rel: RelativePosition) {
        let Some(clean) = RelativePosition::new(rel.rx, rel.ry) else {
            return;
        };
        if let Some(key) = display_key
            && !key.is_empty()
        {
            self.per_display.insert(key.to_owned(), clean);
        }
        self.default_position = Some(clean);
    }

    /// Resets the current display (and shared fallback) back to dead center.
    pub fn reset_display_position(&mut self, display_key: Option<&str>) {
        if let Some(key) = display_key {
            self.per_display.remove(key);
        }
        self.default_position = None;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_relative_position_cleanly_across_different_monitor_sizes() {
        let panel = (660.0_f32, 526.0_f32);
        // External 2560x1440 monitor placed to the right of the MacBook.
        let external = ((1512.0, 25.0), (2560.0_f32, 1415.0_f32));
        // User drags OpenCommand horizontally centered, ~25% down on external monitor.
        let dragged = (1512.0 + 950.0, 25.0 + 222.0);
        let rel = RelativePosition::from_logical_in_work_area(dragged, external, panel);
        assert!((rel.rx - 0.5).abs() < 0.01);
        assert!((rel.ry - 0.25).abs() < 0.01);

        // Unplug external monitor -> now on 14" MacBook built-in display (1512x945).
        let laptop = ((0.0, 37.0), (1512.0_f32, 945.0_f32));
        let mapped = rel.to_logical_in_work_area(laptop, panel);

        // Strictly inside laptop work area and still horizontally centered, ~25% down!
        assert!(mapped.0 >= 0.0 && mapped.0 + 660.0 <= 1512.0);
        assert!(mapped.1 >= 37.0 && mapped.1 + 526.0 <= 37.0 + 945.0);
        assert!((mapped.0 - 426.0).abs() <= 2.0);
        assert!((mapped.1 - (37.0 + 0.25 * (945.0 - 526.0))).abs() <= 2.0);
    }

    #[test]
    fn remembers_per_display_overrides_and_falls_back_to_default() {
        let mut prefs = Prefs::default();
        assert_eq!(prefs.position_for_display(Some("builtin")), RelativePosition::CENTER);

        let ext_pos = RelativePosition { rx: 0.7, ry: 0.2 };
        prefs.set_display_position(Some("ext-1"), ext_pos);
        // Unplugged -> built-in screen inherits the same relative spot automatically.
        assert_eq!(prefs.position_for_display(Some("builtin")), ext_pos);

        // Customize built-in screen specifically -> both displays remember their own spot.
        let laptop_pos = RelativePosition { rx: 0.5, ry: 0.35 };
        prefs.set_display_position(Some("builtin"), laptop_pos);
        assert_eq!(prefs.position_for_display(Some("builtin")), laptop_pos);
        assert_eq!(prefs.position_for_display(Some("ext-1")), ext_pos);

        // Resetting built-in restores center on built-in while external keeps its override.
        prefs.reset_display_position(Some("builtin"));
        assert_eq!(prefs.position_for_display(Some("builtin")), RelativePosition::CENTER);
        assert_eq!(prefs.position_for_display(Some("ext-1")), ext_pos);
    }
}
