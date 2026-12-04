//! Extensible search provider pipeline for OpenCommand.
//!
//! Composes three ultra-fast built-in providers:
//! 1. On-the-fly Math Evaluator (`crate::math`)
//! 2. Clipboard History quick command (`cb`, `clip`, `clipboard`)
//! 3. macOS Application Fuzzy Search & Contextual Predictor (`crate::apps`, `crate::predictor`)

use crate::apps::{AppEntry, AppMatch, search_apps};
use crate::math::{self, MathResult};
use crate::predictor::{AppPredictor, PredictContext};

/// Top 10 apps shown in the list (directly launchable with ⌘1..⌘9 and ⌘0 for #10).
pub const MAX_APP_RESULTS: usize = 10;

#[derive(Clone, Debug)]
pub enum ResultKind {
    Math(MathResult),
    ClipboardCommand { count: usize, initial_filter: String },
    App(AppMatch),
}

#[derive(Clone, Debug)]
pub struct QueryOutput {
    pub items: Vec<ResultKind>,
    pub has_math: bool,
}

impl QueryOutput {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Evaluates `query` across all active providers.
pub fn evaluate_query(
    apps: &[AppEntry],
    predictor: &AppPredictor,
    ctx: &PredictContext,
    query: &str,
    clipboard_count: usize,
) -> QueryOutput {
    let mut items = Vec::with_capacity(MAX_APP_RESULTS + 2);
    let math_result = math::evaluate(query);
    let has_math = math_result.is_some();

    if let Some(res) = math_result {
        items.push(ResultKind::Math(res));
    }

    if !has_math
        && let Some(initial_filter) = match_clipboard_command(query)
    {
        items.push(ResultKind::ClipboardCommand { count: clipboard_count, initial_filter });
    }

    let app_limit = if has_math { 4 } else { MAX_APP_RESULTS };
    let app_matches = search_apps(apps, predictor, ctx, query, app_limit);
    for m in app_matches {
        items.push(ResultKind::App(m));
    }

    QueryOutput { items, has_math }
}

/// Matches intuitive Clipboard History triggers (`cb`, `clip`, `clipboard`, `cb <filter>`, etc.)
/// without colliding with common app prefixes like `Claude` or `Clock`.
fn match_clipboard_command(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "cb" || lower == "paste" || lower == "history" {
        return Some(String::new());
    }
    if lower.len() >= 3
        && ("clipboard".starts_with(&lower) || "clipboard history".starts_with(&lower))
    {
        return Some(String::new());
    }
    for prefix in ["cb ", "clip ", "clipboard "] {
        if lower.starts_with(prefix) {
            return Some(trimmed[prefix.len()..].trim().to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::apps::sample_apps;

    #[test]
    fn math_takes_first_slot_and_apps_rank_cleanly() {
        let apps = sample_apps();
        let pred = AppPredictor::default();
        let ctx = PredictContext::current(None, HashSet::new());

        let math_out = evaluate_query(&apps, &pred, &ctx, "20% of 1450", 5);
        assert!(math_out.has_math);
        assert!(matches!(math_out.items.first(), Some(ResultKind::Math(m)) if m.raw == "290"));

        let app_out = evaluate_query(&apps, &pred, &ctx, "zed", 5);
        assert!(!app_out.has_math);
        assert!(matches!(app_out.items.first(), Some(ResultKind::App(a)) if apps[a.app_index].name == "Zed"));

        let empty_out = evaluate_query(&apps, &pred, &ctx, "", 5);
        assert_eq!(empty_out.len(), 10);
    }

    #[test]
    fn clipboard_command_matches_cleanly_without_hijacking_cl_apps() {
        let apps = sample_apps();
        let pred = AppPredictor::default();
        let ctx = PredictContext::current(None, HashSet::new());

        let clip_out = evaluate_query(&apps, &pred, &ctx, "clip", 7);
        assert!(matches!(
            clip_out.items.first(),
            Some(ResultKind::ClipboardCommand { count: 7, initial_filter }) if initial_filter.is_empty()
        ));

        let cb_filter = evaluate_query(&apps, &pred, &ctx, "cb github", 7);
        assert!(matches!(
            cb_filter.items.first(),
            Some(ResultKind::ClipboardCommand { count: 7, initial_filter }) if initial_filter == "github"
        ));

        let cl_out = evaluate_query(&apps, &pred, &ctx, "cl", 7);
        assert!(!cl_out.items.iter().any(|i| matches!(i, ResultKind::ClipboardCommand { .. })));
    }
}
