//! Local clipboard history store and smart content classifier for OpenCommand.
//!
//! Stores up to 100 deduplicated text/URL/color/code snippets locally in
//! `~/Library/Application Support/OpenCommand/clipboard_history.json`.
//! All disk writes run off the UI thread using atomic rename writes.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::Color;
use serde::{Deserialize, Serialize};

pub const MAX_HISTORY_ENTRIES: usize = 100;
pub const MAX_ENTRY_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    Text,
    Url,
    Color,
    Code,
}

impl ClipKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Url => "Link",
            Self::Color => "Color",
            Self::Code => "Code",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEntry {
    pub id: u64,
    pub text: String,
    /// Single-line normalized preview for crisp list rendering.
    pub preview: String,
    pub kind: ClipKind,
    /// Name of the frontmost app when copied (e.g. "Safari", "Ghostty"), if known.
    pub source_app: Option<String>,
    /// Unix timestamp in seconds when copied.
    pub copied_at: u64,
    pub char_count: usize,
    pub line_count: usize,
}

impl ClipEntry {
    pub fn new(id: u64, text: String, source_app: Option<String>, copied_at: u64) -> Self {
        let preview = make_preview(&text);
        let kind = classify_clip(&text);
        let char_count = text.chars().count();
        let line_count = text.lines().count().max(1);
        Self { id, text, preview, kind, source_app, copied_at, char_count, line_count }
    }

    /// Parses `#RGB` / `#RRGGBB` / `#RRGGBBAA` hex color values for live swatch rendering.
    pub fn parsed_color(&self) -> Option<Color> {
        if self.kind != ClipKind::Color {
            return None;
        }
        parse_hex_color(self.text.trim())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipboardHistory {
    entries: Vec<ClipEntry>,
    next_id: u64,
}

impl ClipboardHistory {
    pub fn load() -> Self {
        let Some(path) = history_path() else {
            return Self::default();
        };
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        let mut store: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        if store.entries.len() > MAX_HISTORY_ENTRIES {
            store.entries.truncate(MAX_HISTORY_ENTRIES);
        }
        let max_id = store.entries.iter().map(|e| e.id).max().unwrap_or(0);
        if store.next_id <= max_id {
            store.next_id = max_id.saturating_add(1);
        }
        store
    }

    pub fn entries(&self) -> &[ClipEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Inserts a newly observed clipboard string, deduplicating and bubbling existing matches
    /// to the top. Returns `true` if the history changed.
    pub fn push(&mut self, text: String, source_app: Option<String>) -> bool {
        self.push_at(text, source_app, now_secs(), true)
    }

    pub fn push_at(
        &mut self,
        text: String,
        source_app: Option<String>,
        copied_at: u64,
        persist: bool,
    ) -> bool {
        if text.trim().is_empty() || text.len() > MAX_ENTRY_BYTES {
            return false;
        }
        // If already at index 0 with identical text, skip redundant churn.
        if let Some(first) = self.entries.first()
            && first.text == text
        {
            return false;
        }

        if let Some(pos) = self.entries.iter().position(|e| e.text == text) {
            let mut existing = self.entries.remove(pos);
            existing.copied_at = copied_at;
            if source_app.is_some() {
                existing.source_app = source_app;
            }
            self.entries.insert(0, existing);
        } else {
            self.next_id = self.next_id.saturating_add(1);
            let entry = ClipEntry::new(self.next_id, text, source_app, copied_at);
            self.entries.insert(0, entry);
            if self.entries.len() > MAX_HISTORY_ENTRIES {
                self.entries.truncate(MAX_HISTORY_ENTRIES);
            }
        }

        if persist {
            self.save_async();
        }
        true
    }

    /// Moves an existing entry (by id) to the top when the user recopies it from OpenCommand.
    pub fn promote_by_id(&mut self, id: u64) -> Option<String> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        let mut entry = self.entries.remove(pos);
        entry.copied_at = now_secs();
        let text = entry.text.clone();
        self.entries.insert(0, entry);
        self.save_async();
        Some(text)
    }

    /// Removes a single entry by id.
    pub fn remove_by_id(&mut self, id: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        self.entries.remove(pos);
        self.save_async();
        true
    }

    /// Clears all stored clipboard history.
    pub fn clear(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        self.entries.clear();
        self.save_async();
    }

    /// Filters entries by `query` (case-insensitive substring / multi-token match across text & source app).
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let terms: Vec<&str> = q.split_whitespace().collect();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let text_lower = entry.text.to_lowercase();
                let app_lower = entry
                    .source_app
                    .as_deref()
                    .map(str::to_lowercase)
                    .unwrap_or_default();
                let kind_lower = entry.kind.label().to_lowercase();
                terms.iter().all(|term| {
                    text_lower.contains(term)
                        || app_lower.contains(term)
                        || kind_lower.contains(term)
                })
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn save_async(&self) {
        let snapshot = self.clone();
        std::thread::spawn(move || {
            snapshot.save_blocking();
        });
    }

    pub fn flush_blocking(&self) {
        self.save_blocking();
    }

    fn save_blocking(&self) {
        let Some(path) = history_path() else {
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

    /// Deterministic sample clipboard entries for headless PNG snapshots and UI tests.
    pub fn sample_fixture() -> Self {
        let now = now_secs();
        let mut store = Self::default();
        let samples: [(&str, Option<&str>, u64); 7] = [
            (
                "cargo build --release --manifest-path ~/dev/opencommand/Cargo.toml",
                Some("Ghostty"),
                now.saturating_sub(42 * 60),
            ),
            (
                "Hey team — shipping the Liquid Glass update this afternoon. Let me know if anything looks off on light mode!",
                Some("Slack"),
                now.saturating_sub(18 * 60),
            ),
            (
                "#38BDF8",
                Some("Cursor"),
                now.saturating_sub(9 * 60),
            ),
            (
                "https://github.com/anomalyco/rune",
                Some("Safari"),
                now.saturating_sub(4 * 60),
            ),
            (
                "fn predict_score(&self, app: &str, ctx: &PredictContext) -> f64 {\n    let markov = self.transition_prob(ctx.frontmost, app);\n    360.0 * markov + self.recency_energy(app, ctx.now_secs)\n}",
                Some("Cursor"),
                now.saturating_sub(95),
            ),
            (
                "#A78BFA",
                Some("Figma"),
                now.saturating_sub(35),
            ),
            (
                "20% of 1450 = 290",
                Some("OpenCommand"),
                now.saturating_sub(10),
            ),
        ];
        for (text, app, ts) in samples {
            store.push_at(text.to_owned(), app.map(str::to_owned), ts, false);
        }
        store
    }
}

/// Compact human-readable relative time (`now`, `2m`, `3h`, `4d`).
pub fn relative_time_short(copied_at: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(copied_at);
    if elapsed < 45 {
        "now".to_owned()
    } else if elapsed < 3600 {
        format!("{}m", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{}h", elapsed / 3600)
    } else {
        format!("{}d", elapsed / 86_400)
    }
}

/// Full friendly relative time (`Just now`, `4m ago`, `2h ago`, `3d ago`).
pub fn relative_time_long(copied_at: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(copied_at);
    if elapsed < 45 {
        "Just now".to_owned()
    } else if elapsed < 3600 {
        format!("{}m ago", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{}h ago", elapsed / 3600)
    } else {
        format!("{}d ago", elapsed / 86_400)
    }
}

fn make_preview(text: &str) -> String {
    let mut out = String::with_capacity(96);
    let mut prev_ws = false;
    for ch in text.trim().chars() {
        if out.len() >= 120 {
            break;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn classify_clip(text: &str) -> ClipKind {
    let trimmed = text.trim();
    if parse_hex_color(trimmed).is_some() {
        return ClipKind::Color;
    }
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return ClipKind::Url;
    }
    if trimmed.contains('\n')
        || trimmed.contains("fn ")
        || trimmed.contains("const ")
        || trimmed.contains("let ")
        || trimmed.contains("import ")
        || trimmed.starts_with("cargo ")
        || trimmed.starts_with("git ")
        || trimmed.starts_with("curl ")
        || trimmed.contains("->")
        || trimmed.contains("=>")
        || (trimmed.contains('{') && trimmed.contains('}'))
    {
        return ClipKind::Code;
    }
    ClipKind::Text
}

fn srgb8_to_linear(c: u8) -> f32 {
    let v = f32::from(c) / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn srgba8(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color {
        r: srgb8_to_linear(r),
        g: srgb8_to_linear(g),
        b: srgb8_to_linear(b),
        a: f32::from(a) / 255.0,
    }
}

fn parse_hex_color(s: &str) -> Option<Color> {
    let hex = s.strip_prefix('#')?;
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    match bytes.len() {
        3 => {
            let r = nibble(bytes[0])? * 17;
            let g = nibble(bytes[1])? * 17;
            let b = nibble(bytes[2])? * 17;
            Some(srgba8(r, g, b, 255))
        }
        6 => {
            let r = (nibble(bytes[0])? << 4) | nibble(bytes[1])?;
            let g = (nibble(bytes[2])? << 4) | nibble(bytes[3])?;
            let b = (nibble(bytes[4])? << 4) | nibble(bytes[5])?;
            Some(srgba8(r, g, b, 255))
        }
        8 => {
            let r = (nibble(bytes[0])? << 4) | nibble(bytes[1])?;
            let g = (nibble(bytes[2])? << 4) | nibble(bytes[3])?;
            let b = (nibble(bytes[4])? << 4) | nibble(bytes[5])?;
            let a = (nibble(bytes[6])? << 4) | nibble(bytes[7])?;
            Some(srgba8(r, g, b, a))
        }
        _ => None,
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn history_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("OpenCommand")
            .join("clipboard_history.json"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_promotes_and_searches_clipboard_entries() {
        let mut hist = ClipboardHistory::default();
        assert!(hist.push_at("hello world".into(), Some("Notes".into()), 100, false));
        assert!(hist.push_at("https://example.com".into(), Some("Safari".into()), 105, false));
        assert!(hist.push_at("#38BDF8".into(), Some("Cursor".into()), 110, false));

        assert_eq!(hist.len(), 3);
        assert_eq!(hist.entries()[0].kind, ClipKind::Color);
        assert!(hist.entries()[0].parsed_color().is_some());
        assert_eq!(hist.entries()[1].kind, ClipKind::Url);

        // Re-copying "hello world" bubbles it to the top without duplicating.
        assert!(hist.push_at("hello world".into(), Some("Slack".into()), 120, false));
        assert_eq!(hist.len(), 3);
        assert_eq!(hist.entries()[0].text, "hello world");
        assert_eq!(hist.entries()[0].source_app.as_deref(), Some("Slack"));

        // Search filters by content or source app name.
        assert_eq!(hist.search("safari").len(), 1);
        assert_eq!(hist.search("example").len(), 1);
        assert_eq!(hist.search("color").len(), 1);
    }

    #[test]
    fn ignores_blank_strings() {
        let mut hist = ClipboardHistory::default();
        assert!(!hist.push_at("   \n\t  ".into(), None, 100, false));
        assert!(hist.is_empty());
    }
}
