//! Fast macOS application indexer and fuzzy matcher.
//!
//! Scans standard macOS application directories on a background thread and ranks
//! matches using exact, prefix, acronym, word-boundary, substring, and subsequence
//! fuzzy scoring paired with OpenCommand's adaptive app usage predictor.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::predictor::{AppPredictor, PredictContext};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCategory {
    Application,
    Utility,
    System,
    User,
}

impl AppCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::Utility => "Utility",
            Self::System => "System",
            Self::User => "User App",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    /// Stable UI key.
    pub id: String,
    /// Canonical resolved path string used as the predictor & workspace identity key.
    pub canonical_id: String,
    /// Clean display name (without `.app`).
    pub name: String,
    /// Pre-lowercased name for zero-allocation matching.
    pub name_lower: String,
    /// Precomputed word/CamelCase initials (e.g., "Activity Monitor" -> "am").
    pub acronym: String,
    /// Filesystem path to the `.app` bundle (used for open/reveal).
    pub path: PathBuf,
    /// Resolved canonical path for icon rasterization (avoids macOS symlink alias arrows).
    pub icon_path: PathBuf,
    /// Display category tag.
    pub category: AppCategory,
}

#[derive(Clone, Debug)]
pub struct PredictionInsight {
    /// Calibrated softmax likelihood percentage (1..=99) among active candidate apps.
    pub percent: u8,
    /// Normalized visual meter fill (0.08..=1.0) for the row's inline probability bar.
    pub bar_fill: f32,
    /// Crisp explanation of the primary signal (e.g. "After ChatGPT", "Just used", "Morning habit").
    pub reason: String,
    /// Whether this prediction was driven by a learned app-to-app workflow transition.
    pub is_workflow: bool,
}

#[derive(Clone, Debug)]
pub struct AppMatch {
    pub app_index: usize,
    pub score: i32,
    pub matched_indices: Vec<usize>,
    pub prediction: Option<PredictionInsight>,
}

impl AppEntry {
    pub fn from_path(path: PathBuf, category: AppCategory) -> Option<Self> {
        let icon_path = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        Self::from_paths(path, icon_path, category)
    }

    fn from_paths(path: PathBuf, icon_path: PathBuf, category: AppCategory) -> Option<Self> {
        let file_name = path.file_name()?.to_str()?;
        let name = file_name
            .strip_suffix(".app")
            .or_else(|| file_name.strip_suffix(".APP"))
            .unwrap_or(file_name)
            .trim()
            .to_owned();
        if name.is_empty() || name.starts_with('.') {
            return None;
        }
        let name_lower = name.to_lowercase();
        let acronym = compute_acronym(&name);
        let id = path.to_string_lossy().into_owned();
        let canonical_id = icon_path.to_string_lossy().into_owned();
        Some(Self { id, canonical_id, name, name_lower, acronym, path, icon_path, category })
    }
}

/// Scans standard macOS application folders. Designed to run on a background thread.
pub fn scan_macos_apps() -> Vec<AppEntry> {
    let mut roots: Vec<(PathBuf, AppCategory, usize)> = vec![
        (PathBuf::from("/Applications"), AppCategory::Application, 2),
        (PathBuf::from("/System/Applications"), AppCategory::System, 2),
        (PathBuf::from("/System/Library/CoreServices/Applications"), AppCategory::Utility, 1),
    ];

    if let Some(home) = std::env::var_os("HOME") {
        let user_apps = PathBuf::from(home).join("Applications");
        roots.push((user_apps, AppCategory::User, 2));
    }

    let mut seen_canonical: HashSet<PathBuf> = HashSet::with_capacity(192);
    let mut seen_names: HashSet<String> = HashSet::with_capacity(192);
    let mut apps: Vec<AppEntry> = Vec::with_capacity(160);

    // Always include Finder.
    let finder = PathBuf::from("/System/Library/CoreServices/Finder.app");
    if finder.exists() {
        register_bundle(&finder, AppCategory::System, &mut seen_canonical, &mut seen_names, &mut apps);
    }

    for (root, default_cat, depth) in roots {
        scan_dir(&root, default_cat, depth, &mut seen_canonical, &mut seen_names, &mut apps);
    }

    apps.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    apps
}

fn scan_dir(
    dir: &Path,
    default_cat: AppCategory,
    depth: usize,
    seen_canonical: &mut HashSet<PathBuf>,
    seen_names: &mut HashSet<String>,
    out: &mut Vec<AppEntry>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }

        // Follow symlinks via `fs::metadata` so symlinked bundles like Safari.app work.
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }

        let is_bundle = fname.ends_with(".app")
            || fname.ends_with(".APP")
            || path
                .canonicalize()
                .ok()
                .and_then(|c| c.extension().map(|e| e.eq_ignore_ascii_case("app")))
                .unwrap_or(false);

        if is_bundle {
            let cat = if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Utilities")) {
                AppCategory::Utility
            } else {
                default_cat
            };
            register_bundle(&path, cat, seen_canonical, seen_names, out);
        } else if depth > 1 {
            scan_dir(&path, default_cat, depth - 1, seen_canonical, seen_names, out);
        }
    }
}

fn register_bundle(
    path: &Path,
    category: AppCategory,
    seen_canonical: &mut HashSet<PathBuf>,
    seen_names: &mut HashSet<String>,
    out: &mut Vec<AppEntry>,
) {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen_canonical.insert(canonical.clone()) {
        return;
    }
    let Some(app) = AppEntry::from_paths(path.to_path_buf(), canonical, category) else {
        return;
    };
    if !seen_names.insert(app.name_lower.clone()) {
        return;
    }
    out.push(app);
}

/// Curated everyday tie-breaker when no personal usage history exists yet.
fn starter_priority(name_lower: &str) -> i32 {
    match name_lower {
        "safari" | "dia" | "arc" | "google chrome" | "firefox" => 120,
        "ghostty" | "warp" | "terminal" | "iterm" => 115,
        "cursor" | "zed" | "xcode" | "visual studio code" | "antigravity" => 110,
        "finder" => 105,
        "notes" | "messages" | "slack" | "discord" => 95,
        "claude" | "chatgpt" | "opencode" => 90,
        "system settings" | "activity monitor" => 85,
        _ => 0,
    }
}

/// Softmax temperature converting raw multi-signal predictor scores into calibrated likelihoods.
const PREDICTION_SOFTMAX_TEMP: f64 = 290.0;
/// Number of top positive-signal candidates included in the softmax normalization denominator.
const SOFTMAX_POOL_SIZE: usize = 15;

/// Searches `apps` against `query`, returning up to `limit` ranked matches.
pub fn search_apps(
    apps: &[AppEntry],
    predictor: &AppPredictor,
    ctx: &PredictContext,
    query: &str,
    limit: usize,
) -> Vec<AppMatch> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        let frontmost_name = ctx.frontmost_app.as_deref().and_then(|front| {
            apps.iter()
                .find(|a| a.canonical_id == front)
                .map(|a| a.name.as_str())
        });

        let mut scored: Vec<(usize, i32, crate::predictor::PredictBreakdown)> = apps
            .iter()
            .enumerate()
            .map(|(idx, app)| {
                let breakdown = predictor.predict_breakdown(&app.canonical_id, ctx);
                let score = (breakdown.score * 10.0).round() as i32 + starter_priority(&app.name_lower);
                (idx, score, breakdown)
            })
            .collect();

        scored.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| apps[a.0].name_lower.cmp(&apps[b.0].name_lower))
        });

        // Compute calibrated softmax likelihoods across top active-signal candidates.
        let positive_pool: Vec<f64> = scored
            .iter()
            .take(SOFTMAX_POOL_SIZE)
            .filter(|(_, _, b)| b.reason.is_some() && b.score > 1.0)
            .map(|(_, _, b)| b.score)
            .collect();

        let (max_score, denom) = if let Some(&first) = positive_pool.first() {
            let sum: f64 = positive_pool
                .iter()
                .map(|&s| ((s - first) / PREDICTION_SOFTMAX_TEMP).exp())
                .sum();
            (first, sum.max(1e-6))
        } else {
            (0.0, 1.0)
        };
        let top_prob = if positive_pool.is_empty() { 0.0 } else { 1.0 / denom };

        scored.truncate(limit);
        return scored
            .into_iter()
            .map(|(app_index, score, breakdown)| {
                let prediction = breakdown.reason.filter(|_| breakdown.score > 1.0).map(|reason| {
                    let prob = ((breakdown.score - max_score) / PREDICTION_SOFTMAX_TEMP).exp() / denom;
                    let percent = (prob * 100.0).round().clamp(1.0, 99.0) as u8;
                    let bar_fill = (prob / top_prob.max(0.35)).powf(0.62).clamp(0.10, 1.0) as f32;
                    let is_workflow = matches!(reason, crate::predictor::PredictReason::AfterFrontmost);
                    PredictionInsight {
                        percent,
                        bar_fill,
                        reason: reason.label(frontmost_name),
                        is_workflow,
                    }
                });
                AppMatch { app_index, score, matched_indices: Vec::new(), prediction }
            })
            .collect();
    }

    let q_chars: Vec<char> = q.chars().collect();
    let mut results: Vec<AppMatch> = Vec::with_capacity(limit.min(32));

    for (idx, app) in apps.iter().enumerate() {
        if let Some((base_score, indices)) = score_app(app, &q, &q_chars) {
            let boost = predictor.query_boost(&app.canonical_id, ctx);
            results.push(AppMatch {
                app_index: idx,
                score: base_score + boost,
                matched_indices: indices,
                prediction: None,
            });
        }
    }

    results.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| apps[a.app_index].name.len().cmp(&apps[b.app_index].name.len()))
            .then_with(|| apps[a.app_index].name_lower.cmp(&apps[b.app_index].name_lower))
    });
    results.truncate(limit);
    results
}

fn score_app(app: &AppEntry, q: &str, q_chars: &[char]) -> Option<(i32, Vec<usize>)> {
    let name_chars: Vec<char> = app.name.chars().collect();
    let lower_chars: Vec<char> = app.name_lower.chars().collect();
    let len_penalty = (name_chars.len() as i32).min(60) * 4;

    if app.name_lower == q {
        return Some((10_000, (0..name_chars.len()).collect()));
    }
    if app.name_lower.starts_with(q) {
        return Some((7_000 - len_penalty, (0..q_chars.len()).collect()));
    }
    if let Some(start_char) = find_word_prefix(&name_chars, &lower_chars, q_chars) {
        let pos_penalty = (start_char as i32) * 20;
        let indices = (start_char..start_char + q_chars.len()).collect();
        return Some((5_600 - pos_penalty - len_penalty, indices));
    }
    if q_chars.len() >= 2 && app.acronym.starts_with(q) {
        let indices = acronym_char_indices(&name_chars, q_chars.len());
        return Some((5_200 - len_penalty, indices));
    }
    if let Some(start_char) = find_subslice(&lower_chars, q_chars) {
        let pos_penalty = (start_char as i32) * 18;
        let indices = (start_char..start_char + q_chars.len()).collect();
        return Some((4_000 - pos_penalty - len_penalty, indices));
    }
    fuzzy_subsequence(&name_chars, &lower_chars, q_chars)
        .map(|(score, indices)| (score - len_penalty, indices))
}

fn find_word_prefix(orig: &[char], lower: &[char], q: &[char]) -> Option<usize> {
    if q.is_empty() || q.len() > lower.len() {
        return None;
    }
    for i in 1..=(lower.len() - q.len()) {
        if is_word_start(orig, i) && &lower[i..i + q.len()] == q {
            return Some(i);
        }
    }
    None
}

fn find_subslice(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_word_start(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = chars[idx - 1];
    let curr = chars[idx];
    prev.is_whitespace()
        || matches!(prev, '-' | '_' | '.' | '/')
        || (prev.is_lowercase() && curr.is_uppercase())
}

fn compute_acronym(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() && is_word_start(&chars, i) {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn acronym_char_indices(chars: &[char], take: usize) -> Vec<usize> {
    let mut indices = Vec::with_capacity(take);
    for (i, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() && is_word_start(chars, i) {
            indices.push(i);
            if indices.len() == take {
                break;
            }
        }
    }
    indices
}

fn fuzzy_subsequence(orig: &[char], lower: &[char], q: &[char]) -> Option<(i32, Vec<usize>)> {
    let mut indices = Vec::with_capacity(q.len());
    let mut score = 1_800i32;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;

    for (i, &ch) in lower.iter().enumerate() {
        if qi < q.len() && ch == q[qi] {
            indices.push(i);
            if is_word_start(orig, i) {
                score += 180;
            }
            if let Some(prev) = prev_match {
                if i == prev + 1 {
                    score += 150;
                } else {
                    let gap = (i - prev - 1) as i32;
                    score -= (gap * 24).min(240);
                }
            } else if i == 0 {
                score += 220;
            } else {
                score -= (i as i32 * 14).min(180);
            }
            prev_match = Some(i);
            qi += 1;
        }
    }

    if qi == q.len() { Some((score.max(200), indices)) } else { None }
}

/// Deterministic app fixture for headless snapshots and unit tests (12 apps so all 10 slots show).
pub fn sample_apps() -> Vec<AppEntry> {
    let items: [(&str, AppCategory); 12] = [
        ("/Applications/Safari.app", AppCategory::System),
        ("/Applications/Ghostty.app", AppCategory::Application),
        ("/Applications/Cursor.app", AppCategory::Application),
        ("/Applications/Zed.app", AppCategory::Application),
        ("/System/Library/CoreServices/Finder.app", AppCategory::System),
        ("/System/Applications/Notes.app", AppCategory::System),
        ("/Applications/Slack.app", AppCategory::Application),
        ("/Applications/Claude.app", AppCategory::Application),
        ("/Applications/Discord.app", AppCategory::Application),
        ("/System/Applications/System Settings.app", AppCategory::System),
        ("/System/Applications/Utilities/Activity Monitor.app", AppCategory::Utility),
        ("/Applications/Warp.app", AppCategory::Application),
    ];
    items
        .into_iter()
        .filter_map(|(p, cat)| AppEntry::from_path(PathBuf::from(p), cat))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_beats_substring_and_acronym_works() {
        let apps = sample_apps();
        let pred = AppPredictor::default();
        let ctx = PredictContext::current(None, HashSet::new());

        let saf = search_apps(&apps, &pred, &ctx, "saf", 10);
        assert_eq!(apps[saf[0].app_index].name, "Safari");

        let am = search_apps(&apps, &pred, &ctx, "am", 10);
        assert_eq!(apps[am[0].app_index].name, "Activity Monitor");

        let ss = search_apps(&apps, &pred, &ctx, "ss", 10);
        assert_eq!(apps[ss[0].app_index].name, "System Settings");

        let ghost = search_apps(&apps, &pred, &ctx, "ghst", 10);
        assert_eq!(apps[ghost[0].app_index].name, "Ghostty");
    }

    #[test]
    fn empty_query_returns_top_ten_apps() {
        let apps = sample_apps();
        let pred = AppPredictor::default();
        let ctx = PredictContext::current(None, HashSet::new());
        let top = search_apps(&apps, &pred, &ctx, "", 10);
        assert_eq!(top.len(), 10);
    }

    #[test]
    fn empty_query_attaches_prediction_percentages_and_reasons() {
        let apps = sample_apps();
        let keys: Vec<(String, &str)> = apps
            .iter()
            .map(|a| (a.canonical_id.clone(), a.name.as_str()))
            .collect();
        let (pred, frontmost, running) = AppPredictor::sample_fixture(&keys);
        let ctx = PredictContext::current(frontmost, running);

        let top = search_apps(&apps, &pred, &ctx, "", 10);
        assert_eq!(top.len(), 10);
        let first_pred = top[0].prediction.as_ref().expect("top app should have prediction insight");
        assert!(first_pred.percent >= 10 && first_pred.percent <= 99);
        assert!(!first_pred.reason.is_empty());
        assert!(
            top.iter()
                .filter_map(|m| m.prediction.as_ref())
                .any(|p| p.is_workflow && p.reason.starts_with("After "))
        );

        // Typed queries should not attach empty-query prediction telemetry.
        let searched = search_apps(&apps, &pred, &ctx, "gho", 10);
        assert!(searched[0].prediction.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scans_real_macos_applications() {
        let apps = scan_macos_apps();
        assert!(apps.len() >= 10, "expected real macOS apps, got {}", apps.len());
        assert!(apps.iter().any(|a| a.name == "Finder"), "Finder should be indexed");
        assert!(apps.iter().any(|a| a.name == "Safari"), "Safari should be indexed");
    }
}
