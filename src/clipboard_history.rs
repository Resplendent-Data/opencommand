//! Local clipboard history store and smart content classifier for OpenCommand.
//!
//! Stores up to 100 deduplicated text, URL, color, code, and image clips locally in
//! `~/Library/Application Support/OpenCommand/clipboard_history.json` (with copied PNG images
//! stored individually under `clipboard_images/<hash>.png` so JSON stays tiny and fast).
//! All disk writes and orphaned image deletions run off the UI thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{ClipboardImage, Color};
use serde::{Deserialize, Serialize};

pub const MAX_HISTORY_ENTRIES: usize = 100;
pub const MAX_ENTRY_BYTES: usize = 64 * 1024;
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    Text,
    Url,
    Color,
    Code,
    Image,
}

impl ClipKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Url => "Link",
            Self::Color => "Color",
            Self::Code => "Code",
            Self::Image => "Image",
        }
    }
}

/// Metadata for an image clip already saved to `clipboard_images/<hash>.png` off-thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipImageMeta {
    pub path: PathBuf,
    pub hash: String,
    pub width: u32,
    pub height: u32,
    pub byte_len: usize,
}

/// Payload returned when promoting a clip for recopying back to the system clipboard.
#[derive(Clone, Debug)]
pub enum PromotedClip {
    Text(String),
    Image { path: Option<PathBuf>, inline_png: Option<Arc<[u8]>> },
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
    /// Path to persisted PNG file for `ClipKind::Image`.
    #[serde(default)]
    pub image_path: Option<PathBuf>,
    /// Content hash used to deduplicate copied images without re-reading disk.
    #[serde(default)]
    pub image_hash: Option<String>,
    #[serde(default)]
    pub image_width: u32,
    #[serde(default)]
    pub image_height: u32,
    #[serde(default)]
    pub image_bytes: usize,
    /// In-memory PNG bytes used strictly for headless fixtures and unit tests (never persisted).
    #[serde(skip)]
    pub inline_png: Option<Arc<[u8]>>,
}

impl ClipEntry {
    pub fn new(id: u64, text: String, source_app: Option<String>, copied_at: u64) -> Self {
        let preview = make_preview(&text);
        let kind = classify_clip(&text);
        let char_count = text.chars().count();
        let line_count = text.lines().count().max(1);
        Self {
            id,
            text,
            preview,
            kind,
            source_app,
            copied_at,
            char_count,
            line_count,
            image_path: None,
            image_hash: None,
            image_width: 0,
            image_height: 0,
            image_bytes: 0,
            inline_png: None,
        }
    }

    pub fn new_image(
        id: u64,
        meta: ClipImageMeta,
        source_app: Option<String>,
        copied_at: u64,
        inline_png: Option<Arc<[u8]>>,
    ) -> Self {
        let preview = if meta.width > 0 && meta.height > 0 {
            format!("Image · {} × {}", meta.width, meta.height)
        } else {
            "Image".to_owned()
        };
        let searchable = format!("image png {}x{} {} × {}", meta.width, meta.height, meta.width, meta.height);
        Self {
            id,
            text: searchable,
            preview,
            kind: ClipKind::Image,
            source_app,
            copied_at,
            char_count: 0,
            line_count: 0,
            image_path: if inline_png.is_some() { None } else { Some(meta.path) },
            image_hash: Some(meta.hash),
            image_width: meta.width,
            image_height: meta.height,
            image_bytes: meta.byte_len,
            inline_png,
        }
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
        // Drop image entries whose backing PNG was manually removed from disk.
        store.entries.retain(|e| {
            if e.kind == ClipKind::Image {
                e.image_path.as_ref().is_some_and(|p| p.is_file())
            } else {
                true
            }
        });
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
            && first.kind != ClipKind::Image
            && first.text == text
        {
            return false;
        }

        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.kind != ClipKind::Image && e.text == text)
        {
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
            self.enforce_capacity(persist);
        }

        if persist {
            self.save_async();
        }
        true
    }

    /// Inserts a newly observed image clip (whose PNG has already been persisted off-thread).
    pub fn push_image(&mut self, meta: ClipImageMeta, source_app: Option<String>) -> bool {
        self.push_image_at(meta, source_app, now_secs(), None, true)
    }

    pub fn push_image_at(
        &mut self,
        meta: ClipImageMeta,
        source_app: Option<String>,
        copied_at: u64,
        inline_png: Option<Arc<[u8]>>,
        persist: bool,
    ) -> bool {
        if meta.byte_len == 0 || meta.byte_len > MAX_IMAGE_BYTES || meta.hash.is_empty() {
            return false;
        }
        // If already at index 0 with identical image hash, skip redundant churn.
        if let Some(first) = self.entries.first()
            && first.kind == ClipKind::Image
            && first.image_hash.as_deref() == Some(meta.hash.as_str())
        {
            return false;
        }

        if let Some(pos) = self.entries.iter().position(|e| {
            e.kind == ClipKind::Image && e.image_hash.as_deref() == Some(meta.hash.as_str())
        }) {
            let mut existing = self.entries.remove(pos);
            existing.copied_at = copied_at;
            if source_app.is_some() {
                existing.source_app = source_app;
            }
            if existing.image_path.is_none() && inline_png.is_none() {
                existing.image_path = Some(meta.path);
            }
            self.entries.insert(0, existing);
        } else {
            self.next_id = self.next_id.saturating_add(1);
            let entry = ClipEntry::new_image(self.next_id, meta, source_app, copied_at, inline_png);
            self.entries.insert(0, entry);
            self.enforce_capacity(persist);
        }

        if persist {
            self.save_async();
        }
        true
    }

    fn enforce_capacity(&mut self, delete_orphans: bool) {
        if self.entries.len() <= MAX_HISTORY_ENTRIES {
            return;
        }
        let evicted: Vec<ClipEntry> = self.entries.drain(MAX_HISTORY_ENTRIES..).collect();
        if delete_orphans {
            let paths = self.orphan_image_paths(&evicted);
            remove_files_async(paths);
        }
    }

    /// Moves an existing entry (by id) to the top when the user recopies it from OpenCommand.
    pub fn promote_by_id(&mut self, id: u64) -> Option<PromotedClip> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        let mut entry = self.entries.remove(pos);
        entry.copied_at = now_secs();
        let payload = if entry.kind == ClipKind::Image {
            PromotedClip::Image {
                path: entry.image_path.clone(),
                inline_png: entry.inline_png.clone(),
            }
        } else {
            PromotedClip::Text(entry.text.clone())
        };
        self.entries.insert(0, entry);
        self.save_async();
        Some(payload)
    }

    /// Removes a single entry by id and cleans up any unreferenced image file.
    pub fn remove_by_id(&mut self, id: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        let removed = self.entries.remove(pos);
        let orphans = self.orphan_image_paths(&[removed]);
        remove_files_async(orphans);
        self.save_async();
        true
    }

    /// Clears all stored clipboard history and removes saved image files off-thread.
    pub fn clear(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let removed: Vec<ClipEntry> = std::mem::take(&mut self.entries);
        let paths: Vec<PathBuf> = removed
            .into_iter()
            .filter_map(|e| e.image_path)
            .collect();
        remove_files_async(paths);
        self.save_async();
    }

    fn orphan_image_paths(&self, removed: &[ClipEntry]) -> Vec<PathBuf> {
        removed
            .iter()
            .filter_map(|e| {
                let path = e.image_path.as_ref()?;
                let still_referenced = self
                    .entries
                    .iter()
                    .any(|other| other.image_path.as_ref() == Some(path));
                if still_referenced { None } else { Some(path.clone()) }
            })
            .collect()
    }

    /// Filters entries by `query` (case-insensitive multi-token match across text, kind, dimensions, and source app).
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

    /// Deterministic sample clipboard entries (including a real PNG image) for headless PNG snapshots and UI tests.
    pub fn sample_fixture() -> Self {
        let now = now_secs();
        let mut store = Self::default();
        let samples: [(&str, Option<&str>, u64); 6] = [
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
        ];
        for (text, app, ts) in samples {
            store.push_at(text.to_owned(), app.map(str::to_owned), ts, false);
        }

        // Add a realistic synthesized gradient card PNG at index 1 (right below the latest text clip).
        if let Some((png, w, h)) = sample_fixture_png() {
            let hash = hash_bytes_hex(&png);
            let meta = ClipImageMeta {
                path: PathBuf::from(format!("fixture-{hash}.png")),
                hash,
                width: w,
                height: h,
                byte_len: png.len(),
            };
            store.push_image_at(
                meta,
                Some("Preview".to_owned()),
                now.saturating_sub(20),
                Some(png),
                false,
            );
        }

        store.push_at(
            "20% of 1450 = 290".to_owned(),
            Some("OpenCommand".to_owned()),
            now.saturating_sub(10),
            false,
        );
        store
    }
}

/// Persists validated PNG bytes into `~/Library/Application Support/OpenCommand/clipboard_images/`
/// on a background thread and returns lightweight metadata for the UI thread.
pub fn persist_image_png(png: &[u8], width: u32, height: u32) -> Option<ClipImageMeta> {
    if png.is_empty() || png.len() > MAX_IMAGE_BYTES || width == 0 || height == 0 {
        return None;
    }
    let dir = images_dir()?;
    fs::create_dir_all(&dir).ok()?;
    let hash = hash_bytes_hex(png);
    let path = dir.join(format!("{hash}.png"));
    if !path.is_file() {
        let tmp = dir.join(format!("{hash}.png.tmp"));
        fs::write(&tmp, png).ok()?;
        fs::rename(&tmp, &path).ok()?;
    }
    Some(ClipImageMeta { path, hash, width, height, byte_len: png.len() })
}

fn remove_files_async(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for p in paths {
            let _ = fs::remove_file(p);
        }
    });
}

/// Synthesizes a sleek 320×200 aurora-glass gradient PNG purely in memory for snapshots & tests.
fn sample_fixture_png() -> Option<(Arc<[u8]>, u32, u32)> {
    let (w, h) = (320u32, 200u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let ny = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let nx = x as f32 / (w - 1) as f32;
            // Deep midnight-indigo to vibrant sky/violet aurora glow.
            let g1 = (1.0 - ((nx - 0.28).hypot(ny - 0.35) * 1.45)).clamp(0.0, 1.0).powi(2);
            let g2 = (1.0 - ((nx - 0.76).hypot(ny - 0.62) * 1.35)).clamp(0.0, 1.0).powi(2);
            let mut r = 18.0 + 36.0 * g1 + 148.0 * g2;
            let mut g = 24.0 + 165.0 * g1 + 78.0 * g2;
            let mut b = 46.0 + 205.0 * g1 + 190.0 * g2;

            // Subtle frosted floating card silhouette inside the sample screenshot.
            if (44..276).contains(&x) && (46..154).contains(&y) {
                let border = x == 44 || x == 275 || y == 46 || y == 153;
                let mix = if border { 0.32 } else { 0.14 };
                r = r * (1.0 - mix) + 255.0 * mix;
                g = g * (1.0 - mix) + 255.0 * mix;
                b = b * (1.0 - mix) + 255.0 * mix;
            }

            let i = ((y * w + x) * 4) as usize;
            rgba[i] = r.clamp(0.0, 255.0) as u8;
            rgba[i + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[i + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[i + 3] = 255;
        }
    }
    let clip_img = ClipboardImage::from_rgba(w, h, &rgba)?;
    Some((Arc::from(clip_img.png()), w, h))
}

/// Fast 128-bit content hash (split FNV-1a + length) encoded as lowercase hex.
pub fn hash_bytes_hex(bytes: &[u8]) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4 ^ (bytes.len() as u64);
    for (idx, &b) in bytes.iter().enumerate() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= u64::from(b).wrapping_add((idx as u64).wrapping_mul(31));
        h2 = h2.wrapping_mul(0x9e3779b185ebca87);
    }
    format!("{h1:016x}{h2:016x}")
}

/// Human-readable byte size (`840 B`, `248 KB`, `1.4 MB`).
pub fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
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

/// Reads PNG bytes for an image clip (`inline_png` or backing `path` on disk).
pub fn read_image_clip_png(path: Option<&Path>, inline_png: Option<&Arc<[u8]>>) -> Option<Vec<u8>> {
    if let Some(bytes) = inline_png {
        return Some(bytes.to_vec());
    }
    let path = path?;
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some(bytes)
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

fn app_support_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("OpenCommand"),
    )
}

fn history_path() -> Option<PathBuf> {
    Some(app_support_dir()?.join("clipboard_history.json"))
}

fn images_dir() -> Option<PathBuf> {
    Some(app_support_dir()?.join("clipboard_images"))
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
    fn stores_deduplicates_and_searches_image_clips() {
        let mut hist = ClipboardHistory::default();
        let (png, w, h) = sample_fixture_png().expect("sample png");
        let hash = hash_bytes_hex(&png);
        let meta = ClipImageMeta {
            path: PathBuf::from("test.png"),
            hash: hash.clone(),
            width: w,
            height: h,
            byte_len: png.len(),
        };
        assert!(hist.push_image_at(meta.clone(), Some("Preview".into()), 100, Some(png.clone()), false));
        assert!(hist.push_at("hello".into(), Some("Notes".into()), 105, false));
        assert_eq!(hist.len(), 2);
        assert_eq!(hist.entries()[1].kind, ClipKind::Image);
        assert_eq!(hist.entries()[1].preview, "Image · 320 × 200");

        // Re-copying identical image promotes it to top without duplicating.
        assert!(hist.push_image_at(meta, Some("Safari".into()), 110, Some(png), false));
        assert_eq!(hist.len(), 2);
        assert_eq!(hist.entries()[0].kind, ClipKind::Image);
        assert_eq!(hist.entries()[0].source_app.as_deref(), Some("Safari"));

        // Searchable by "image", dimensions, and source app.
        assert_eq!(hist.search("image").len(), 1);
        assert_eq!(hist.search("320x200").len(), 1);
        assert_eq!(hist.search("safari").len(), 1);
    }

    #[test]
    fn ignores_blank_strings() {
        let mut hist = ClipboardHistory::default();
        assert!(!hist.push_at("   \n\t  ".into(), None, 100, false));
        assert!(hist.is_empty());
    }
}
