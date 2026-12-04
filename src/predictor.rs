//! Adaptive multi-signal app prediction model for OpenCommand.
//!
//! Learns your application habits continuously from:
//! 1. Passive macOS app switches (`NSWorkspaceDidActivateApplicationNotification`)
//! 2. Explicit OpenCommand launches (higher learning weight)
//! 3. One-time cold-start bootstrap from macOS Spotlight `kMDItemLastUsedDate` & `kMDItemUseCount`
//!
//! Combines four decayed signals at prediction time:
//! - **Markov transition probability** `P(app | frontmost_app)` (learns workflows like Cursor -> Ghostty)
//! - **Multi-timescale exponential recency** (20-minute working set + 3-day momentum)
//! - **Circadian time-of-day + weekday/weekend affinity** (smoothed 24-hour Gaussian kernel)
//! - **Long-term baseline habit & currently-running workspace bonus**
//!
//! Stored locally in `~/Library/Application Support/OpenCommand/usage_model.json` and persisted off-thread.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Half-life for immediate working-set recency (20 minutes).
const SHORT_HALF_LIFE_SECS: f64 = 20.0 * 60.0;
/// Half-life for medium-term weekly momentum (3 days).
const MED_HALF_LIFE_SECS: f64 = 3.0 * 24.0 * 3600.0;
/// Half-life for app-to-app Markov transitions (14 days).
const TRANSITION_HALF_LIFE_SECS: f64 = 14.0 * 24.0 * 3600.0;
/// Maximum tracked outgoing Markov neighbors per source app.
const MAX_TRANSITIONS_PER_APP: usize = 12;
/// Minimum seconds between background passive-observation saves.
const PASSIVE_SAVE_INTERVAL_SECS: u64 = 25;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TransitionEdge {
    pub weight: f64,
    pub last_updated: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppStats {
    /// Total observed activations (explicit + passive).
    pub total_uses: f64,
    /// Explicit OpenCommand launches.
    #[serde(alias = "lumen_launches")]
    pub explicit_launches: u32,
    /// Last time this app was used (Unix seconds).
    pub last_used: u64,
    /// Short-term exponentially-decayed energy (20m half-life).
    pub short_energy: f64,
    /// Medium-term exponentially-decayed energy (3d half-life).
    pub med_energy: f64,
    /// Last timestamp when energies were decayed/updated.
    pub energy_updated: u64,
    /// 24-hour local-time usage histogram (slowly decayed).
    pub hour_hist: [f32; 24],
    /// Weekday vs weekend usage weights.
    pub weekday_hits: f32,
    pub weekend_hits: f32,
    /// Seeded macOS Spotlight use count (`kMDItemUseCount`), used gently during cold start.
    pub spotlight_uses: u32,
    /// Outgoing Markov transitions: `next_app_key -> TransitionEdge`.
    pub transitions: HashMap<String, TransitionEdge>,
}

impl Default for AppStats {
    fn default() -> Self {
        Self {
            total_uses: 0.0,
            explicit_launches: 0,
            last_used: 0,
            short_energy: 0.0,
            med_energy: 0.0,
            energy_updated: 0,
            hour_hist: [0.0; 24],
            weekday_hits: 0.0,
            weekend_hits: 0.0,
            spotlight_uses: 0,
            transitions: HashMap::new(),
        }
    }
}

/// Time-of-day bucket used to explain circadian habit predictions concisely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeBucket {
    Morning,
    Afternoon,
    Evening,
    LateNight,
    Weekend,
}

impl TimeBucket {
    pub fn from_context(hour: usize, is_weekend: bool, weekend_dominant: bool) -> Self {
        if is_weekend && weekend_dominant {
            return Self::Weekend;
        }
        match hour % 24 {
            5..=11 => Self::Morning,
            12..=16 => Self::Afternoon,
            17..=21 => Self::Evening,
            _ => Self::LateNight,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Morning => "Morning habit",
            Self::Afternoon => "Afternoon habit",
            Self::Evening => "Evening habit",
            Self::LateNight => "Late-night habit",
            Self::Weekend => "Weekend habit",
        }
    }
}

/// Primary human-readable signal explaining why OpenCommand predicted an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredictReason {
    AfterFrontmost,
    JustUsed { mins_ago: u64 },
    TimeHabit(TimeBucket),
    Frequent,
    Recent,
    Running,
}

impl PredictReason {
    pub fn label(self, frontmost_name: Option<&str>) -> String {
        match self {
            Self::AfterFrontmost => match frontmost_name {
                Some(name) if !name.is_empty() => format!("After {name}"),
                _ => "Usual next".to_owned(),
            },
            Self::JustUsed { mins_ago } => {
                if mins_ago <= 1 {
                    "Just used".to_owned()
                } else {
                    format!("{mins_ago}m ago")
                }
            }
            Self::TimeHabit(bucket) => bucket.label().to_owned(),
            Self::Frequent => "Frequent".to_owned(),
            Self::Recent => "Recent".to_owned(),
            Self::Running => "Open now".to_owned(),
        }
    }
}

/// Decomposed prediction score and dominant attribution for one app.
#[derive(Clone, Copy, Debug)]
pub struct PredictBreakdown {
    pub score: f64,
    pub reason: Option<PredictReason>,
}

/// Runtime context snapshot used to rank predicted apps.
#[derive(Clone, Debug)]
pub struct PredictContext {
    pub now_secs: u64,
    pub local_hour: usize,
    pub is_weekend: bool,
    /// Canonical key of the macOS app currently in front (before Lumen opened).
    pub frontmost_app: Option<String>,
    /// Canonical keys of currently running regular user apps.
    pub running_apps: HashSet<String>,
}

impl PredictContext {
    pub fn current(frontmost_app: Option<String>, running_apps: HashSet<String>) -> Self {
        let now_secs = now_secs();
        let (local_hour, is_weekend) = local_time_parts(now_secs);
        Self { now_secs, local_hour, is_weekend, frontmost_app, running_apps }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppPredictor {
    apps: HashMap<String, AppStats>,
    /// Total observed events (used to know when the model has real learned data).
    total_observations: u64,
    /// Whether Spotlight cold-start seeding has already been applied.
    seeded_from_spotlight: bool,
    #[serde(skip)]
    last_observed_app: Option<String>,
    #[serde(skip)]
    last_observed_at: u64,
    #[serde(skip)]
    last_saved_at: u64,
}

impl AppPredictor {
    /// Loads the persisted usage model (migrating legacy `Lumen` data if present).
    pub fn load() -> Self {
        for candidate in [model_path(), legacy_lumen_model_path()].into_iter().flatten() {
            if let Ok(bytes) = fs::read(&candidate)
                && let Ok(mut model) = serde_json::from_slice::<Self>(&bytes)
            {
                model.last_saved_at = now_secs();
                return model;
            }
        }

        // Seamless migration from earlier frecency.json if it exists.
        let mut model = Self::default();
        if let Some(legacy) = legacy_frecency_path()
            && let Ok(bytes) = fs::read(&legacy)
            && let Ok(parsed) = serde_json::from_slice::<LegacyFrecency>(&bytes)
        {
            for (path_key, entry) in parsed.entries {
                let key = canonical_key(Path::new(&path_key));
                let stats = model.apps.entry(key).or_default();
                stats.explicit_launches = entry.count;
                stats.total_uses = f64::from(entry.count) * 2.0;
                stats.last_used = entry.last_used;
                stats.energy_updated = entry.last_used;
                stats.med_energy = f64::from(entry.count);
                model.total_observations += u64::from(entry.count);
            }
        }
        model
    }

    pub fn needs_spotlight_seed(&self) -> bool {
        !self.seeded_from_spotlight
    }

    /// Merges one-time macOS Spotlight metadata (`last_used`, `use_count`) as a gentle prior
    /// so suggestions are personalized immediately on first launch.
    pub fn apply_spotlight_seed(&mut self, seeds: Vec<(String, Option<u64>, u32)>) {
        self.seeded_from_spotlight = true;
        let now = now_secs();
        for (app_key, last_used, use_count) in seeds {
            let stats = self.apps.entry(app_key).or_default();
            if use_count > stats.spotlight_uses {
                stats.spotlight_uses = use_count;
            }
            if let Some(ts) = last_used
                && ts <= now + 3600
                && ts > stats.last_used
            {
                stats.last_used = ts;
                if stats.energy_updated == 0 {
                    stats.energy_updated = ts;
                    // Seed gentle medium energy for apps used in the past few days.
                    let age = now.saturating_sub(ts) as f64;
                    stats.med_energy = (1.5 * decay_factor(age, MED_HALF_LIFE_SECS)).max(stats.med_energy);
                }
            }
        }
        self.save_async(true);
    }

    /// Records a passive macOS app activation (e.g. clicking or Cmd-Tabbing into an app).
    pub fn record_activation(&mut self, app_key: &str) {
        let now = now_secs();
        self.record_event_at(app_key, now, 1.0, false);
        self.save_async(false);
    }

    /// Records an explicit launch triggered through OpenCommand (higher learning confidence).
    pub fn record_explicit_launch(&mut self, app_key: &str) {
        let now = now_secs();
        self.record_event_at(app_key, now, 2.2, true);
        self.save_async(true);
    }

    /// Deterministic core update (used directly by unit tests as well as runtime hooks).
    pub fn record_event_at(&mut self, app_key: &str, now: u64, weight: f64, is_explicit_launch: bool) {
        // Deduplicate rapid double-notifications for the same app within 3 seconds.
        if !is_explicit_launch
            && self.last_observed_app.as_deref() == Some(app_key)
            && now.saturating_sub(self.last_observed_at) < 3
        {
            return;
        }

        // Update first-order Markov transition `prev_app -> app_key`.
        if let Some(prev) = self.last_observed_app.clone()
            && prev != app_key
            && now.saturating_sub(self.last_observed_at) <= 4 * 3600
        {
            let prev_stats = self.apps.entry(prev).or_default();
            let edge = prev_stats.transitions.entry(app_key.to_owned()).or_default();
            let dt = now.saturating_sub(edge.last_updated) as f64;
            let decayed = if edge.last_updated == 0 {
                0.0
            } else {
                edge.weight * decay_factor(dt, TRANSITION_HALF_LIFE_SECS)
            };
            edge.weight = decayed + weight;
            edge.last_updated = now;
            prune_transitions(&mut prev_stats.transitions, now);
        }

        let (hour, is_weekend) = local_time_parts(now);
        let stats = self.apps.entry(app_key.to_owned()).or_default();

        if stats.energy_updated > 0 {
            let dt = now.saturating_sub(stats.energy_updated) as f64;
            stats.short_energy *= decay_factor(dt, SHORT_HALF_LIFE_SECS);
            stats.med_energy *= decay_factor(dt, MED_HALF_LIFE_SECS);
            // Gently forget older hourly histograms over multi-week periods so habits evolve.
            if dt > 24.0 * 3600.0 {
                let hist_decay = decay_factor(dt, 45.0 * 24.0 * 3600.0) as f32;
                for h in &mut stats.hour_hist {
                    *h *= hist_decay;
                }
                stats.weekday_hits *= hist_decay;
                stats.weekend_hits *= hist_decay;
            }
        }

        stats.short_energy = (stats.short_energy + weight).min(40.0);
        stats.med_energy = (stats.med_energy + weight).min(120.0);
        stats.energy_updated = now;
        stats.last_used = stats.last_used.max(now);
        stats.total_uses += weight;
        if is_explicit_launch {
            stats.explicit_launches = stats.explicit_launches.saturating_add(1);
        }
        stats.hour_hist[hour % 24] += weight as f32;
        if is_weekend {
            stats.weekend_hits += weight as f32;
        } else {
            stats.weekday_hits += weight as f32;
        }

        self.total_observations = self.total_observations.saturating_add(1);
        self.last_observed_app = Some(app_key.to_owned());
        self.last_observed_at = now;
    }

    /// Predicts a contextual likelihood score and primary explanation for `app_key`.
    pub fn predict_breakdown(&self, app_key: &str, ctx: &PredictContext) -> PredictBreakdown {
        let mut markov_pts = 0.0;
        let mut short_pts = 0.0;
        let mut med_recency_pts = 0.0;
        let mut circadian_pts = 0.0;
        let mut habit_pts = 0.0;
        let mut running_pts = 0.0;
        let mut mins_since_last: Option<u64> = None;
        let mut weekend_dominant = false;

        // 1. Markov transition probability P(app | frontmost_app).
        if let Some(front) = ctx.frontmost_app.as_deref()
            && front != app_key
            && let Some(front_stats) = self.apps.get(front)
        {
            let mut total_w = 0.0;
            let mut target_w = 0.0;
            for (dst, edge) in &front_stats.transitions {
                let dt = ctx.now_secs.saturating_sub(edge.last_updated) as f64;
                let w = edge.weight * decay_factor(dt, TRANSITION_HALF_LIFE_SECS);
                total_w += w;
                if dst == app_key {
                    target_w = w;
                }
            }
            if target_w > 0.0 {
                // Laplace-smoothed transition probability.
                let prob = target_w / (total_w + 2.0);
                markov_pts = 360.0 * prob;
            }
        }

        if let Some(stats) = self.apps.get(app_key) {
            // 2. Multi-timescale exponential recency (short working set + 3-day momentum).
            let dt_energy = ctx.now_secs.saturating_sub(stats.energy_updated) as f64;
            let short = if stats.energy_updated > 0 {
                stats.short_energy * decay_factor(dt_energy, SHORT_HALF_LIFE_SECS)
            } else {
                0.0
            };
            let med = if stats.energy_updated > 0 {
                stats.med_energy * decay_factor(dt_energy, MED_HALF_LIFE_SECS)
            } else {
                0.0
            };
            short_pts = 240.0 * (short.ln_1p() / 2.5).min(1.4);
            med_recency_pts = 200.0 * (med.ln_1p() / 3.5).min(1.3);

            // Smooth last-used recency curve (bridges Spotlight cold-start timestamps too).
            if stats.last_used > 0 {
                let age_secs = ctx.now_secs.saturating_sub(stats.last_used);
                mins_since_last = Some(age_secs / 60);
                let age_hours = age_secs as f64 / 3600.0;
                let recency_curve = 1.0 / (1.0 + age_hours / 8.0);
                med_recency_pts += 170.0 * recency_curve;
            }

            // 3. Smoothed circadian time-of-day + weekday/weekend affinity.
            let hist_sum: f32 = stats.hour_hist.iter().sum();
            if hist_sum >= 2.0 {
                let h = ctx.local_hour % 24;
                let kernel_mass = 0.50 * stats.hour_hist[h]
                    + 0.20 * stats.hour_hist[(h + 23) % 24]
                    + 0.20 * stats.hour_hist[(h + 1) % 24]
                    + 0.05 * stats.hour_hist[(h + 22) % 24]
                    + 0.05 * stats.hour_hist[(h + 2) % 24];
                // Uniform expectation over 24 hours with kernel sum=1 is 1/24; normalize gently.
                let hour_lift = (f64::from(kernel_mass) / f64::from(hist_sum + 2.0) * 6.0).min(1.0);
                let day_total = stats.weekday_hits + stats.weekend_hits;
                let day_ratio = if day_total >= 2.0 {
                    let match_hits = if ctx.is_weekend { stats.weekend_hits } else { stats.weekday_hits };
                    let r = f64::from(match_hits) / f64::from(day_total);
                    weekend_dominant = ctx.is_weekend && r >= 0.65;
                    r
                } else {
                    0.5
                };
                circadian_pts = 150.0 * hour_lift * (0.65 + 0.7 * day_ratio);
            }

            // 4. Long-term habit baseline (observed uses + Spotlight historical use count).
            let combined_uses =
                stats.total_uses + f64::from(stats.explicit_launches) * 1.5 + f64::from(stats.spotlight_uses) * 0.35;
            if combined_uses > 0.0 {
                habit_pts = 38.0 * combined_uses.ln_1p().min(8.5);
            }
        }

        // 5. Mild bonus for apps currently running in your active workspace.
        let is_frontmost = ctx.frontmost_app.as_deref() == Some(app_key);
        if ctx.running_apps.contains(app_key) && !is_frontmost {
            running_pts = 48.0;
        }

        let raw_total = markov_pts + short_pts + med_recency_pts + circadian_pts + habit_pts + running_pts;
        let score = if is_frontmost { raw_total * 0.42 } else { raw_total };

        let reason = if raw_total <= 1.0 {
            None
        } else {
            // Pick the most informative dominant signal explaining why this app surfaced.
            if markov_pts >= 55.0 && markov_pts >= raw_total * 0.22 {
                Some(PredictReason::AfterFrontmost)
            } else if short_pts >= 70.0
                && short_pts >= habit_pts * 0.85
                && let Some(mins) = mins_since_last
                && mins <= 30
            {
                Some(PredictReason::JustUsed { mins_ago: mins })
            } else if circadian_pts >= 65.0
                && circadian_pts >= short_pts
                && circadian_pts >= habit_pts * 0.65
            {
                let bucket = TimeBucket::from_context(ctx.local_hour, ctx.is_weekend, weekend_dominant);
                Some(PredictReason::TimeHabit(bucket))
            } else if habit_pts >= med_recency_pts * 0.9 && habit_pts >= 90.0 {
                Some(PredictReason::Frequent)
            } else if med_recency_pts >= 60.0 {
                if let Some(mins) = mins_since_last
                    && mins <= 25
                {
                    Some(PredictReason::JustUsed { mins_ago: mins })
                } else {
                    Some(PredictReason::Recent)
                }
            } else if running_pts > 0.0 {
                Some(PredictReason::Running)
            } else if habit_pts > 0.0 {
                Some(PredictReason::Frequent)
            } else {
                Some(PredictReason::Recent)
            }
        };

        PredictBreakdown { score, reason }
    }

    /// Predicts a contextual likelihood score for `app_key` when the search bar is empty.
    pub fn predict_score(&self, app_key: &str, ctx: &PredictContext) -> f64 {
        self.predict_breakdown(app_key, ctx).score
    }

    /// Deterministic learned predictor state for headless visual snapshots and UI tests.
    pub fn sample_fixture(
        app_keys: &[(String, &str)],
    ) -> (Self, Option<String>, HashSet<String>) {
        let now = now_secs();
        let (local_hour, is_weekend) = local_time_parts(now);
        let mut pred = Self { seeded_from_spotlight: true, ..Default::default() };

        let find_key = |needle: &str| -> Option<String> {
            app_keys
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(needle))
                .map(|(k, _)| k.clone())
        };

        let mut running = HashSet::new();
        let frontmost = find_key("Claude").or_else(|| find_key("Cursor"));

        // Strong Markov workflow: Claude/Cursor -> Ghostty (and Safari).
        if let (Some(src), Some(ghostty)) = (&frontmost, find_key("Ghostty")) {
            for i in 0..6 {
                let t = now.saturating_sub(3600 - i * 240);
                pred.record_event_at(src, t, 1.0, false);
                pred.record_event_at(&ghostty, t + 25, 1.4, true);
            }
            running.insert(ghostty);
        }
        // Very recently used Cursor.
        if let Some(cursor) = find_key("Cursor") {
            pred.record_event_at(&cursor, now.saturating_sub(180), 2.2, true);
            pred.record_event_at(&cursor, now.saturating_sub(620), 1.2, false);
            running.insert(cursor);
        }
        // Time-of-day habit: Safari at current hour across multiple days.
        if let Some(safari) = find_key("Safari") {
            let stats = pred.apps.entry(safari.clone()).or_default();
            stats.hour_hist[local_hour % 24] = 14.0;
            stats.hour_hist[(local_hour + 23) % 24] = 5.0;
            if is_weekend {
                stats.weekend_hits = 16.0;
                stats.weekday_hits = 4.0;
            } else {
                stats.weekday_hits = 16.0;
                stats.weekend_hits = 4.0;
            }
            stats.total_uses = 14.0;
            stats.last_used = now.saturating_sub(2 * 3600);
            stats.energy_updated = now.saturating_sub(2 * 3600);
            stats.med_energy = 5.0;
            pred.total_observations += 14;
            running.insert(safari);
        }
        // Frequent go-to: Zed.
        if let Some(zed) = find_key("Zed") {
            let stats = pred.apps.entry(zed.clone()).or_default();
            stats.total_uses = 42.0;
            stats.explicit_launches = 18;
            stats.spotlight_uses = 90;
            stats.last_used = now.saturating_sub(5 * 3600);
            stats.energy_updated = now.saturating_sub(5 * 3600);
            stats.med_energy = 4.0;
            pred.total_observations += 20;
        }
        // Recent: Slack & Notes.
        if let Some(slack) = find_key("Slack") {
            pred.record_event_at(&slack, now.saturating_sub(48 * 60), 1.4, false);
            running.insert(slack);
        }
        if let Some(notes) = find_key("Notes") {
            let stats = pred.apps.entry(notes.clone()).or_default();
            stats.total_uses = 6.0;
            stats.last_used = now.saturating_sub(7 * 3600);
            stats.energy_updated = now.saturating_sub(7 * 3600);
            stats.med_energy = 1.8;
            pred.total_observations += 6;
        }
        // Currently open: Finder & Discord.
        if let Some(finder) = find_key("Finder") {
            running.insert(finder);
        }
        if let Some(discord) = find_key("Discord") {
            running.insert(discord);
        }

        (pred, frontmost, running)
    }

    /// Bounded tie-breaker boost (0..=900) used when filtering by a typed search query.
    pub fn query_boost(&self, app_key: &str, ctx: &PredictContext) -> i32 {
        (self.predict_score(app_key, ctx) * 0.85).round().clamp(0.0, 900.0) as i32
    }

    /// Flushes the model to disk synchronously (called cleanly on quit).
    pub fn flush_blocking(&self) {
        self.save_blocking();
    }

    fn save_async(&mut self, force: bool) {
        let now = now_secs();
        if !force && now.saturating_sub(self.last_saved_at) < PASSIVE_SAVE_INTERVAL_SECS {
            return;
        }
        self.last_saved_at = now;
        let snapshot = self.clone();
        std::thread::spawn(move || {
            snapshot.save_blocking();
        });
    }

    fn save_blocking(&self) {
        let Some(path) = model_path() else {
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

/// Canonical string key for matching `NSWorkspace` bundle URLs to indexed `AppEntry` records.
pub fn canonical_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn decay_factor(elapsed_secs: f64, half_life_secs: f64) -> f64 {
    if elapsed_secs <= 0.0 || half_life_secs <= 0.0 {
        return 1.0;
    }
    0.5_f64.powf(elapsed_secs / half_life_secs)
}

fn prune_transitions(map: &mut HashMap<String, TransitionEdge>, now: u64) {
    if map.len() <= MAX_TRANSITIONS_PER_APP {
        return;
    }
    let mut scored: Vec<(String, f64)> = map
        .iter()
        .map(|(k, e)| {
            let dt = now.saturating_sub(e.last_updated) as f64;
            (k.clone(), e.weight * decay_factor(dt, TRANSITION_HALF_LIFE_SECS))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let keep: HashSet<String> = scored
        .into_iter()
        .take(MAX_TRANSITIONS_PER_APP)
        .map(|(k, _)| k)
        .collect();
    map.retain(|k, _| keep.contains(k));
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Computes local `(hour_0_23, is_weekend)` cleanly without external date crates.
fn local_time_parts(unix_secs: u64) -> (usize, bool) {
    // Approximate local offset from `TZ` or UTC fallback via macOS `localtime_r` is unnecessary
    // if we check standard Unix day math, or on macOS we can read local offset via libc?
    // Even cleaner: derive local hour using `local_utc_offset_secs()` computed once per session.
    let offset = local_utc_offset_secs();
    let local = (unix_secs as i64).saturating_add(offset);
    let secs_in_day = local.rem_euclid(86_400);
    let hour = (secs_in_day / 3600) as usize;
    // Jan 1 1970 was Thursday (day 4, with Sunday=0, Saturday=6).
    let days_since_epoch = local.div_euclid(86_400);
    let weekday = (days_since_epoch + 4).rem_euclid(7);
    let is_weekend = weekday == 0 || weekday == 6;
    (hour, is_weekend)
}

/// Queries the system local UTC offset once (via `date +%z` off-path or cached fallback).
fn local_utc_offset_secs() -> i64 {
    use std::sync::OnceLock;
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        let Ok(out) = std::process::Command::new("/bin/date").arg("+%z").output() else {
            return 0;
        };
        let Ok(s) = std::str::from_utf8(&out.stdout) else {
            return 0;
        };
        let t = s.trim();
        if t.len() < 5 {
            return 0;
        }
        let sign = if t.starts_with('-') { -1 } else { 1 };
        let hh: i64 = t[1..3].parse().unwrap_or(0);
        let mm: i64 = t[3..5].parse().unwrap_or(0);
        sign * (hh * 3600 + mm * 60)
    })
}

fn model_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("OpenCommand")
            .join("usage_model.json"),
    )
}

fn legacy_lumen_model_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Lumen")
            .join("usage_model.json"),
    )
}

fn legacy_frecency_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Lumen")
            .join("frecency.json"),
    )
}

#[derive(Deserialize)]
struct LegacyEntry {
    count: u32,
    last_used: u64,
}

#[derive(Deserialize)]
struct LegacyFrecency {
    entries: HashMap<String, LegacyEntry>,
}

/// Runs a single background `mdls` batch to read macOS `kMDItemLastUsedDate` and `kMDItemUseCount`
/// for cold-start personalization. Silently returns empty if Spotlight metadata is unavailable.
#[cfg(target_os = "macos")]
pub fn fetch_spotlight_cold_start(paths: &[PathBuf]) -> Vec<(String, Option<u64>, u32)> {
    if paths.is_empty() {
        return Vec::new();
    }
    let mut cmd = std::process::Command::new("/usr/bin/mdls");
    cmd.args(["-raw", "-nullMarker", "-", "-name", "kMDItemLastUsedDate", "-name", "kMDItemUseCount"]);
    for p in paths {
        cmd.arg(p);
    }
    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    // `mdls -raw` separates every attribute value with NUL (`\0`) in (lastUsed, useCount) pairs.
    let fields: Vec<&str> = output
        .stdout
        .split(|&b| b == 0)
        .filter_map(|chunk| std::str::from_utf8(chunk).ok())
        .collect();

    // Note: `mdls` outputs requested attributes sorted alphabetically per file:
    // `kMDItemLastUsedDate` comes before `kMDItemUseCount`.
    let mut seeds = Vec::with_capacity(paths.len());
    for (idx, path) in paths.iter().enumerate() {
        let base = idx * 2;
        if base + 1 >= fields.len() {
            break;
        }
        let date_str = fields[base].trim();
        let count_str = fields[base + 1].trim();
        let last_used = parse_mdls_utc_timestamp(date_str);
        let use_count = count_str.parse::<u32>().unwrap_or(0);
        if last_used.is_some() || use_count > 0 {
            seeds.push((canonical_key(path), last_used, use_count));
        }
    }
    seeds
}

#[cfg(not(target_os = "macos"))]
pub fn fetch_spotlight_cold_start(_paths: &[PathBuf]) -> Vec<(String, Option<u64>, u32)> {
    Vec::new()
}

/// Parses `mdls` date format `"YYYY-MM-DD HH:MM:SS +0000"` into Unix seconds.
fn parse_mdls_utc_timestamp(s: &str) -> Option<u64> {
    if s == "-" || s == "(null)" || s.len() < 19 {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    if !(1970..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's civil-from-days algorithm (UTC).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec;
    u64::try_from(secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_markov_transitions_and_predicts_next_app() {
        let mut pred = AppPredictor::default();
        let t0 = 1_750_000_000u64;

        // Repeatedly switch Cursor -> Ghostty.
        for i in 0..5 {
            let t = t0 + i * 120;
            pred.record_event_at("cursor", t, 1.0, false);
            pred.record_event_at("ghostty", t + 30, 1.0, false);
        }
        // Separately use Slack occasionally.
        pred.record_event_at("slack", t0 + 1000, 1.0, false);

        let ctx = PredictContext {
            now_secs: t0 + 1100,
            local_hour: 10,
            is_weekend: false,
            frontmost_app: Some("cursor".to_owned()),
            running_apps: HashSet::new(),
        };

        let ghostty_score = pred.predict_score("ghostty", &ctx);
        let slack_score = pred.predict_score("slack", &ctx);
        let cursor_score = pred.predict_score("cursor", &ctx);

        assert!(
            ghostty_score > slack_score,
            "Markov transition Cursor->Ghostty should beat Slack: {ghostty_score} vs {slack_score}"
        );
        assert!(
            ghostty_score > cursor_score,
            "Next-app prediction should beat currently-frontmost Cursor: {ghostty_score} vs {cursor_score}"
        );
    }

    #[test]
    fn learns_time_of_day_habits() {
        let mut pred = AppPredictor::default();
        let day_secs = 86_400u64;
        // Align to UTC midnight base and build history at two opposite hours of the day.
        let base = 1_750_032_000u64;
        let offset = local_utc_offset_secs();
        let local_midnight = ((base as i64 + offset).div_euclid(86_400) * 86_400 - offset) as u64;

        for d in 0..6 {
            pred.record_event_at("morning-mail", local_midnight + d * day_secs + 9 * 3600, 1.0, false);
            pred.record_event_at("evening-game", local_midnight + d * day_secs + 21 * 3600, 1.0, false);
        }

        let morning_ctx = PredictContext {
            now_secs: local_midnight + 6 * day_secs + 9 * 3600,
            local_hour: 9,
            is_weekend: false,
            frontmost_app: None,
            running_apps: HashSet::new(),
        };
        let evening_ctx = PredictContext {
            now_secs: local_midnight + 6 * day_secs + 21 * 3600,
            local_hour: 21,
            is_weekend: false,
            frontmost_app: None,
            running_apps: HashSet::new(),
        };

        assert!(
            pred.predict_score("morning-mail", &morning_ctx)
                > pred.predict_score("evening-game", &morning_ctx)
        );
        assert!(
            pred.predict_score("evening-game", &evening_ctx)
                > pred.predict_score("morning-mail", &evening_ctx)
        );
    }

    #[test]
    fn parses_mdls_timestamp_accurately() {
        let ts = parse_mdls_utc_timestamp("2026-12-04 13:03:16 +0000").unwrap();
        assert!(ts > 1_790_000_000);
        assert!(parse_mdls_utc_timestamp("(null)").is_none());
        assert!(parse_mdls_utc_timestamp("-").is_none());
    }
}
