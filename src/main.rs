#![deny(unsafe_code)]

mod apps;
mod clipboard_history;
mod icons;
mod macos_observer;
mod math;
mod predictor;
mod prefs;
mod provider;
mod state;
mod theme;
mod updater;
mod view;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{
    App, AppHandle, AppSpec, Key, KeyEvent, Shortcut, Tray, TrayEvent, TrayItem, TraySpec, Tx,
    WindowOptions,
};

use crate::apps::scan_macos_apps;
use crate::clipboard_history::ClipboardHistory;
use crate::macos_observer::{MacAppObserver, MacClipboardMonitor, snapshot_workspace};
use crate::predictor::{AppPredictor, fetch_spotlight_cold_start};
use crate::prefs::Prefs;
use crate::state::{INITIAL_HEIGHT, OpenCommandState, PANEL_WIDTH};
use crate::updater::{BackgroundUpdater, UpdateState};

const APP_ID: &str = "dev.opencommand.launcher";
const DEFAULT_HOTKEY: &str = "cmd+space";
const FALLBACK_HOTKEY: &str = "ctrl+space";

struct CliConfig {
    hotkey: String,
    start_hidden: bool,
    auto_hide_on_blur: bool,
    rune_args: Vec<String>,
}

fn parse_cli() -> CliConfig {
    let mut hotkey =
        std::env::var("OPENCOMMAND_HOTKEY").unwrap_or_else(|_| DEFAULT_HOTKEY.to_owned());
    let mut start_hidden = false;
    let mut auto_hide_on_blur = true;
    let mut rune_args = Vec::new();

    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--hotkey" => {
                if let Some(val) = iter.next() {
                    hotkey = val;
                }
            }
            "--hidden" => start_hidden = true,
            "--no-auto-hide" => auto_hide_on_blur = false,
            _ => rune_args.push(arg),
        }
    }

    CliConfig { hotkey, start_hidden, auto_hide_on_blur, rune_args }
}

fn format_hotkey_label(spec: &str) -> String {
    let mut parts = Vec::new();
    for raw in spec.split('+') {
        let token = raw.trim().to_ascii_lowercase();
        let sym = match token.as_str() {
            "cmd" | "super" | "meta" | "command" => "⌘".to_owned(),
            "opt" | "alt" | "option" => "⌥".to_owned(),
            "ctrl" | "control" => "⌃".to_owned(),
            "shift" => "⇧".to_owned(),
            "space" => "Space".to_owned(),
            other => other.to_uppercase(),
        };
        parts.push(sym);
    }
    if parts.len() <= 1 {
        return parts.into_iter().next().unwrap_or_else(|| "⌘ Space".to_owned());
    }
    let last = parts.pop().unwrap_or_default();
    format!("{} {last}", parts.concat())
}

struct TrayMenuState {
    hotkey_label: String,
    login_enabled: bool,
    login_supported: bool,
    update_state: UpdateState,
}

fn build_tray_menu(menu: &TrayMenuState) -> Vec<TrayItem> {
    vec![
        TrayItem::action("toggle", format!("Toggle OpenCommand ({})", menu.hotkey_label)),
        TrayItem::action("clipboard", "Clipboard History"),
        TrayItem::action("center", "Center on Screen"),
        TrayItem::action("rescan", "Rescan Applications"),
        TrayItem::Separator,
        TrayItem::action("update", menu.update_state.menu_label())
            .enabled(menu.update_state.menu_enabled()),
        TrayItem::check("login", "Launch at Login", menu.login_enabled)
            .enabled(menu.login_supported),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit OpenCommand"),
    ]
}

fn refresh_tray_menu(
    tray_slot: &Arc<Mutex<Option<Tray>>>,
    menu_state: &Arc<Mutex<TrayMenuState>>,
) {
    let items = {
        let Ok(guard) = menu_state.lock() else {
            return;
        };
        build_tray_menu(&guard)
    };
    if let Ok(guard) = tray_slot.lock()
        && let Some(t) = guard.as_ref()
    {
        t.set_menu(items);
    }
}

fn spawn_app_scan(handle: AppHandle<OpenCommandState>) {
    std::thread::spawn(move || {
        let apps = scan_macos_apps();
        let predictor = AppPredictor::load();
        let clip_history = ClipboardHistory::load();
        let needs_seed = predictor.needs_spotlight_seed();
        let paths: Vec<PathBuf> = if needs_seed {
            apps.iter().map(|a| a.path.clone()).collect()
        } else {
            Vec::new()
        };

        handle.update(move |s, tx| {
            s.set_clipboard_history(clip_history, tx.scale());
            s.set_indexed_apps(apps, predictor, tx.scale());
            tx.instant();
        });

        // One-time background cold-start seed from macOS Spotlight `kMDItemLastUsedDate`/`kMDItemUseCount`.
        if needs_seed && !paths.is_empty() {
            let seeds = fetch_spotlight_cold_start(&paths);
            if !seeds.is_empty() {
                handle.update(move |s, tx| {
                    s.apply_spotlight_seed(seeds, tx.scale());
                    tx.instant();
                });
            }
        }
    });
}

fn on_app_key(s: &mut OpenCommandState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Escape => {
            if s.mode == state::PanelMode::Clipboard {
                s.exit_clipboard_mode(tx);
            } else {
                s.dismiss(tx);
            }
            true
        }
        Key::Command('v') if ev.mods.shift => {
            s.toggle_clipboard_mode(tx);
            true
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        _ => false,
    }
}

fn main() {
    // Overlap Metal GPU & shader setup before AppKit finishes launching.
    rune::prewarm_gpu();

    let cfg = parse_cli();
    let headless = rune::is_headless();

    if !headless && !rune::single_instance(APP_ID) {
        return;
    }

    let initial_prefs = if headless { Prefs::default() } else { Prefs::load() };

    let hotkey_label = format_hotkey_label(&cfg.hotkey);
    let initial_hotkey = cfg.hotkey.clone();
    let initial_label = hotkey_label.clone();
    let auto_hide = cfg.auto_hide_on_blur && !headless;

    let spec = AppSpec::<OpenCommandState> {
        setup: Some(|s, waker| {
            s.init_icon_cache(waker);
        }),
        poll: Some(|s, now, tx| s.poll_timers(now, tx)),
        on_key: Some(on_app_key),
        scenes: &[
            ("apps", |s| s.load_scene_fixture("", 0, true)),
            ("search", |s| s.load_scene_fixture("gho", 0, true)),
            ("math", |s| s.load_scene_fixture("20% of 1450", 0, false)),
            ("math-currency", |s| s.load_scene_fixture("$49.99 * 3 + 8.5%", 0, false)),
            ("math-copied", |s| {
                s.load_scene_fixture("sqrt(144) + 2^8", 0, false);
                s.copy_toast = state::CopyToast::Showing {
                    label: "Copied".to_owned(),
                    expires_at: 10.0,
                    hide_at: None,
                };
            }),
            ("cmd-hold", |s| {
                s.load_scene_fixture("", 1, true);
                s.cmd_held = true;
            }),
            ("clipboard", |s| s.load_clipboard_scene_fixture("", 3, true)),
            ("clipboard-image", |s| s.load_clipboard_scene_fixture("", 1, true)),
            ("clipboard-color", |s| s.load_clipboard_scene_fixture("", 2, true)),
            ("clipboard-cmd", |s| s.load_scene_fixture("clip", 0, true)),
            ("empty", |s| s.load_scene_fixture("xyzzy", 0, false)),
        ],
        ..AppSpec::new(
            "OpenCommand",
            (PANEL_WIDTH, INITIAL_HEIGHT),
            || OpenCommandState::new("⌘ Space".to_owned(), true, Prefs::default()),
            view::view,
        )
    };

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));
    let observer_slot: Rc<RefCell<Option<MacAppObserver>>> = Rc::new(RefCell::new(None));
    let clipboard_slot: Rc<RefCell<Option<MacClipboardMonitor>>> = Rc::new(RefCell::new(None));
    let updater_slot: Rc<RefCell<Option<BackgroundUpdater>>> = Rc::new(RefCell::new(None));

    let mut app = App::new(spec)
        .args(cfg.rune_args)
        .configured_options(
            WindowOptions::launcher_panel()
                .macos(|m| m.corner_radius(20.0).shadow(true)),
        )
        .fit_content_height()
        .srgb_blend(true)
        .accessory()
        .keep_running()
        .on_placement(|s, placement, tx| s.handle_placement(placement, tx))
        .on_modifiers(|s, mods, _| s.cmd_held = mods.cmd)
        .on_focus(|s, focused, tx| {
            if !focused && s.auto_hide_on_blur {
                s.dismiss(tx);
            }
        })
        .on_reopen(|s, _, tx| {
            s.summon(tx);
            true
        })
        .on_quit(|s, _| {
            s.predictor.flush_blocking();
            s.clipboard_history.flush_blocking();
            if s.pending_pos_save_at.take().is_some() {
                s.prefs.save_async();
            }
        })
        .centered();

    let handle = app.handle();
    let init_handle = handle.clone();
    let init_label = initial_label.clone();
    app = app.init(move || {
        let mut s = OpenCommandState::new(init_label, auto_hide, initial_prefs);
        s.handle = Some(init_handle);
        s
    });

    if !headless {
        app = app.global_shortcut(&initial_hotkey, |s, tx| s.toggle(tx));

        let ready_handle = handle.clone();
        let ready_tray = tray_slot.clone();
        let ready_observer = observer_slot.clone();
        let ready_clipboard = clipboard_slot.clone();
        let ready_updater = updater_slot.clone();
        let start_hidden = cfg.start_hidden;
        let requested_hotkey = cfg.hotkey.clone();
        let requested_label = hotkey_label.clone();
        let mut did_ready = false;

        app = app.on_ready(move |win| {
            let win_handle = win.clone();
            ready_handle.update(move |s, _| {
                s.window = Some(win_handle);
            });

            if did_ready {
                return;
            }
            did_ready = true;

            // Check if the requested global hotkey conflicted (e.g. Spotlight or Raycast owns cmd+space).
            let mut active_label = requested_label.clone();
            let errors = ready_handle.take_shortcut_errors();
            if !errors.is_empty() {
                let owner = requested_hotkey
                    .parse::<Shortcut>()
                    .ok()
                    .and_then(|sc| ready_handle.shortcut_owner(&sc));
                if let Some(who) = owner {
                    eprintln!(
                        "opencommand: {requested_hotkey} is currently held by {who}; falling back to {FALLBACK_HOTKEY}"
                    );
                } else {
                    eprintln!(
                        "opencommand: could not bind {requested_hotkey} ({:?}); falling back to {FALLBACK_HOTKEY}",
                        errors[0]
                    );
                }
                if !FALLBACK_HOTKEY.eq_ignore_ascii_case(&requested_hotkey)
                    && let Ok(sc) = FALLBACK_HOTKEY.parse::<Shortcut>()
                    && ready_handle.register_shortcut(sc, |s, tx| s.toggle(tx)).is_ok()
                {
                    active_label = format_hotkey_label(FALLBACK_HOTKEY);
                    let lbl = active_label.clone();
                    ready_handle.update(move |s, tx| {
                        s.hotkey_label = lbl;
                        tx.instant();
                    });
                    eprintln!("opencommand: bound fallback hotkey {FALLBACK_HOTKEY} ({active_label})");
                }
            }

            // Snapshot active macOS workspace & attach event-driven active-app observer.
            let snap = snapshot_workspace();
            ready_handle.update(move |s, tx| {
                s.set_workspace_snapshot(snap.frontmost, snap.running);
                tx.instant();
            });
            let obs_handle = ready_handle.clone();
            let screen_handle = ready_handle.clone();
            if let Some(observer) = MacAppObserver::start(
                move |bundle_path| {
                    obs_handle.update(move |s, tx| {
                        s.observe_app_activation(&bundle_path, tx.scale());
                    });
                },
                move || {
                    screen_handle.update(|s, tx| {
                        s.handle_screen_change(tx);
                    });
                },
            ) {
                *ready_observer.borrow_mut() = Some(observer);
            }

            // Start lightweight background NSPasteboard monitor (captures text & images; skips password managers).
            let clip_handle = ready_handle.clone();
            if let Some(monitor) = MacClipboardMonitor::start(move |clip, source_app| {
                clip_handle.update(move |s, tx| {
                    s.observe_clipboard(clip, source_app, tx.scale());
                });
            }) {
                *ready_clipboard.borrow_mut() = Some(monitor);
            }

            // Install native macOS menu bar item after frame 1.
            let tray_handle = ready_handle.clone();
            let tray_for_cb = ready_tray.clone();
            let menu_state = Arc::new(Mutex::new(TrayMenuState {
                hotkey_label: active_label.clone(),
                login_enabled: false,
                login_supported: false,
                update_state: UpdateState::Idle,
            }));
            let menu_for_cb = menu_state.clone();

            let initial_items = {
                let guard = menu_state.lock().expect("menu state lock");
                build_tray_menu(&guard)
            };
            let tray_spec = TraySpec::new(APP_ID, "OpenCommand", icons::macos_tray_icon())
                .tooltip(format!("OpenCommand — {active_label} to search"))
                .menu(initial_items);

            if let Ok(tray) = Tray::new(tray_spec, move |event| match event {
                TrayEvent::Activate { .. } => {
                    tray_handle.update(|s, tx| s.toggle(tx));
                }
                TrayEvent::Menu(id) => match id.as_str() {
                    "toggle" => tray_handle.update(|s, tx| s.toggle(tx)),
                    "clipboard" => tray_handle.update(|s, tx| s.summon_clipboard(tx)),
                    "center" => tray_handle.update(|s, tx| {
                        s.reset_position_to_center();
                        s.summon(tx);
                    }),
                    "rescan" => spawn_app_scan(tray_handle.clone()),
                    "update" => {
                        let current = menu_for_cb
                            .lock()
                            .map(|g| g.update_state.clone())
                            .unwrap_or(UpdateState::Idle);
                        match current {
                            UpdateState::Ready { .. } | UpdateState::Available { .. } => {
                                tray_handle.update(|s, tx| s.trigger_update_action(tx));
                            }
                            _ => {
                                let upd_handle = tray_handle.clone();
                                let upd_tray = tray_for_cb.clone();
                                let upd_menu = menu_for_cb.clone();
                                updater::spawn_manual_check(move |new_state| {
                                    if let Ok(mut g) = upd_menu.lock() {
                                        g.update_state = new_state.clone();
                                    }
                                    refresh_tray_menu(&upd_tray, &upd_menu);
                                    upd_handle.update(move |s, _| {
                                        s.update_state = new_state;
                                    });
                                });
                            }
                        }
                    }
                    "login" => {
                        let tray_ref = tray_for_cb.clone();
                        let menu_ref = menu_for_cb.clone();
                        std::thread::spawn(move || {
                            let current = menu_ref.lock().map(|g| g.login_enabled).unwrap_or(false);
                            if let Ok(status) = rune::login_item::set_enabled(!current) {
                                let enabled = status.is_enabled();
                                if let Ok(mut g) = menu_ref.lock() {
                                    g.login_enabled = enabled;
                                    g.login_supported = true;
                                }
                                refresh_tray_menu(&tray_ref, &menu_ref);
                            }
                        });
                    }
                    "quit" => tray_handle.quit(),
                    _ => {}
                },
                _ => {}
            }) {
                if let Ok(mut slot) = ready_tray.lock() {
                    *slot = Some(tray);
                }

                // Check launch-at-login availability off-thread (only supported when bundled as .app).
                let tray_login = ready_tray.clone();
                let menu_login = menu_state.clone();
                std::thread::spawn(move || {
                    let status = rune::login_item::status();
                    let supported = !matches!(
                        status,
                        rune::login_item::LoginItemStatus::Unsupported
                            | rune::login_item::LoginItemStatus::NotFound
                    );
                    let enabled = status.is_enabled();
                    if let Ok(mut g) = menu_login.lock() {
                        g.login_enabled = enabled;
                        g.login_supported = supported;
                    }
                    if supported {
                        refresh_tray_menu(&tray_login, &menu_login);
                    }
                });
            }

            // Start periodic background auto-update checks against GitHub Releases.
            let upd_handle = ready_handle.clone();
            let upd_tray = ready_tray.clone();
            let upd_menu = menu_state.clone();
            if let Some(bg_updater) = BackgroundUpdater::start(move |new_state| {
                if let Ok(mut g) = upd_menu.lock() {
                    g.update_state = new_state.clone();
                }
                refresh_tray_menu(&upd_tray, &upd_menu);
                upd_handle.update(move |s, _| {
                    s.update_state = new_state;
                });
            }) {
                *ready_updater.borrow_mut() = Some(bg_updater);
            }

            // Index macOS apps + usage model off the UI thread.
            spawn_app_scan(ready_handle.clone());

            // Show the launcher panel immediately on first launch unless `--hidden` was passed.
            if !start_hidden {
                ready_handle.update(|s, tx| s.summon(tx));
            }
        });
    }

    app.run();
    drop(updater_slot.borrow_mut().take());
    drop(clipboard_slot.borrow_mut().take());
    drop(observer_slot.borrow_mut().take());
    if let Ok(mut slot) = tray_slot.lock() {
        drop(slot.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, PathAction, Runtime, Shell, WindowPlacement};

    fn make_runtime(query: &str) -> Runtime<OpenCommandState> {
        let mut state = OpenCommandState::new("⌘ Space".to_owned(), true, Prefs::default());
        state.load_scene_fixture(query, 0, false);
        let mut rt = Runtime::new(
            state,
            view::view,
            (PANEL_WIDTH, INITIAL_HEIGHT),
            Env::new(true, 2.0),
        );
        rt.frame(0.0);
        rt
    }

    #[test]
    fn typing_math_renders_hero_card_and_copies_on_return() {
        let mut rt = make_runtime("");
        rt.key(KeyEvent::from(Key::Text("20% of 1450".into())));
        rt.frame(1.0 / 60.0);

        assert!(rt.state.results.has_math);
        assert!(rt.find("math-hero").is_some());
        assert!(rt.find("math-answer").is_some());

        let mem = rune::clipboard::memory();
        rt.use_clipboard(&mem);
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);

        assert!(rt.state.is_copied_showing());
    }

    #[test]
    fn searching_apps_navigates_and_launches_or_reveals() {
        let mut rt = make_runtime("");
        rt.key(KeyEvent::from(Key::Text("gho".into())));
        rt.frame(1.0 / 60.0);

        assert!(!rt.state.results.has_math);
        assert_eq!(rt.state.results.len(), 1);

        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);
        let reqs = rt.take_path_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].action, PathAction::Open);
        assert!(reqs[0].path.ends_with("Ghostty.app"));
        assert_eq!(rt.shell_request, Some(Shell::Close));
    }

    #[test]
    fn cmd_return_reveals_in_finder_and_escape_dismisses() {
        let mut rt = make_runtime("saf");
        let mut ev = KeyEvent::from(Key::Enter);
        ev.mods.cmd = true;
        rt.key(ev);
        rt.frame(1.0 / 60.0);

        let reqs = rt.take_path_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].action, PathAction::Reveal);
        assert!(reqs[0].path.ends_with("Safari.app"));

        let mut rt2 = make_runtime("");
        rt2.key(KeyEvent::from(Key::Escape));
        rt2.frame(1.0 / 60.0);
        assert_eq!(rt2.shell_request, Some(Shell::Close));
    }

    #[test]
    fn top_ten_apps_support_cmd_1_through_cmd_0() {
        let mut rt = make_runtime("");
        assert_eq!(rt.state.results.len(), 10);

        // ⌘0 launches the 10th app (index 9).
        let expected_tenth = match &rt.state.results.items[9] {
            provider::ResultKind::App(m) => rt.state.apps[m.app_index].path.clone(),
            _ => panic!("expected 10th item to be an app"),
        };
        rt.key(KeyEvent::from(Key::Command('0')));
        rt.frame(1.0 / 60.0);
        let reqs = rt.take_path_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].action, PathAction::Open);
        assert_eq!(reqs[0].path, expected_tenth);
    }

    #[test]
    fn memorizes_user_drag_across_screens_ignores_unplug_clamps_and_resets_to_center() {
        let mut rt = make_runtime("");
        // Initial settled placement on a 2560x1440 external monitor (logical work area 2560x1415).
        let ext_work = ((3024, 50), (5120, 2830)); // physical at 2x => logical ((1512, 25), (2560, 1415))
        let first = WindowPlacement {
            position: (4924, 938),
            content_size: (1320, 1052),
            scale: 2.0,
            work_area: Some(ext_work),
            ..Default::default()
        };
        rt.update(|s, tx| {
            s.handle_placement(first, tx);
        });
        assert!(rt.state.prefs.default_position.is_none());

        // User drags OpenCommand slightly above center on the external monitor:
        // logical (1512 + 950 = 2462, 25 + 222 = 247) => physical (4924, 494) at 2x.
        let dragged = WindowPlacement {
            position: (4924, 494),
            content_size: (1320, 1052),
            scale: 2.0,
            work_area: Some(ext_work),
            ..Default::default()
        };
        rt.update(|s, tx| {
            s.handle_placement(dragged, tx);
        });
        let saved = rt
            .state
            .prefs
            .default_position
            .expect("drag should save normalized relative position");
        assert!((saved.rx - 0.5).abs() < 0.02);
        assert!((saved.ry - 0.25).abs() < 0.02);
        assert_eq!(rt.state.prefs.per_display.len(), 1);

        // Simulate unplugging the external monitor: macOS notifies screen change and briefly
        // shoves the window into a weird corner (0, 37) on the MacBook display.
        rt.update(|s, tx| {
            s.handle_screen_change(tx);
        });
        let os_clamped_corner = WindowPlacement {
            position: (0, 74),
            content_size: (1320, 1052),
            scale: 2.0,
            work_area: Some(((0, 74), (3024, 1890))), // logical 1512x945 MacBook screen
            ..Default::default()
        };
        rt.update(|s, tx| {
            s.handle_placement(os_clamped_corner, tx);
        });
        // The OS corner shove during unplug MUST NOT overwrite the user's memorized relative spot!
        assert_eq!(rt.state.prefs.default_position, Some(saved));

        // Summoning on the MacBook display maps the exact same relative spot cleanly inside bounds.
        let laptop = macos_observer::ScreenInfo {
            key: "builtin-610-a043".to_owned(),
            work_area: ((0.0, 37.0), (1512.0, 945.0)),
        };
        let target = rt.state.target_position_for_screen(&laptop, INITIAL_HEIGHT);
        assert!(target.0 >= 0.0 && target.0 + f64::from(PANEL_WIDTH) <= 1512.0);
        assert!(target.1 >= 37.0 && target.1 + f64::from(INITIAL_HEIGHT) <= 37.0 + 945.0);
        assert!((target.0 - 426.0).abs() <= 4.0);

        // Resetting clears the memorized drag offset back to dead center.
        rt.update(|s, _| {
            s.reset_position_to_center();
        });
        assert!(rt.state.prefs.default_position.is_none());
        let centered = rt.state.target_position_for_screen(&laptop, INITIAL_HEIGHT);
        assert_eq!(centered, (426.0, 247.0));
    }

    #[test]
    fn clipboard_mode_opens_via_cmd_shift_v_filters_and_recopies_on_return() {
        let mut rt = make_runtime("");
        let mem = rune::clipboard::memory();
        rt.use_clipboard(&mem);

        let mut ev = KeyEvent::from(Key::Command('v'));
        ev.mods.shift = true;
        rt.key(ev);
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.state.mode, state::PanelMode::Clipboard);
        assert!(rt.find("clipboard-split").is_some());
        assert_eq!(rt.state.clip_matches.len(), 8);

        rt.key(KeyEvent::from(Key::Text("github".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.clip_matches.len(), 1);

        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.shell_request, Some(Shell::Close));
        assert_eq!(rt.state.mode, state::PanelMode::Launcher);
        assert_eq!(
            mem.text().as_deref().map(String::as_str),
            Some("https://github.com/anomalyco/rune")
        );
        // Recopying promotes the entry to the top of clipboard history.
        assert_eq!(
            rt.state.clipboard_history.entries()[0].text,
            "https://github.com/anomalyco/rune"
        );
    }

    #[test]
    fn clipboard_command_in_launcher_enters_clipboard_with_inline_filter() {
        let mut rt = make_runtime("");
        rt.key(KeyEvent::from(Key::Text("cb cursor".into())));
        rt.frame(1.0 / 60.0);

        assert!(matches!(
            rt.state.results.items.first(),
            Some(provider::ResultKind::ClipboardCommand { initial_filter, .. }) if initial_filter == "cursor"
        ));

        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.state.mode, state::PanelMode::Clipboard);
        assert_eq!(rt.state.query.text, "cursor");
        assert_eq!(rt.state.clip_matches.len(), 2);
    }

    #[test]
    fn clipboard_shortcuts_recopy_delete_and_return_to_launcher() {
        let mut rt = make_runtime("");
        let mem = rune::clipboard::memory();
        rt.use_clipboard(&mem);

        // Open clipboard mode directly via toggle.
        let mut ev = KeyEvent::from(Key::Command('v'));
        ev.mods.shift = true;
        rt.key(ev);
        rt.frame(1.0 / 60.0);

        // ⌘C recopies without closing and shows the copied toast.
        let first_text = rt.state.clipboard_history.entries()[0].text.clone();
        rt.key(KeyEvent::from(Key::Command('c')));
        rt.frame(1.0 / 60.0);
        assert_eq!(mem.text().as_deref().map(String::as_str), Some(first_text.as_str()));
        assert!(rt.state.is_copied_showing());
        assert_eq!(rt.shell_request, None);

        // Delete top item with ⌘⌫.
        let before = rt.state.clipboard_history.len();
        let mut del = KeyEvent::from(Key::Backspace);
        del.mods.cmd = true;
        rt.key(del);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.clipboard_history.len(), before - 1);

        // Escape from Clipboard mode returns to Launcher mode without closing; second Escape closes.
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.mode, state::PanelMode::Launcher);
        assert_eq!(rt.shell_request, None);

        // Re-enter and verify Backspace on empty search also returns cleanly to Launcher mode.
        let mut ev2 = KeyEvent::from(Key::Command('v'));
        ev2.mods.shift = true;
        rt.key(ev2);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.mode, state::PanelMode::Clipboard);

        // ⌘2 recopies the 2nd clip and closes instantaneously.
        let second_text = rt.state.clipboard_history.entries()[1].text.clone();
        rt.key(KeyEvent::from(Key::Command('2')));
        rt.frame(1.0 / 60.0);
        assert_eq!(mem.text().as_deref().map(String::as_str), Some(second_text.as_str()));
        assert_eq!(rt.shell_request, Some(Shell::Close));
    }

    #[test]
    fn clipboard_image_filters_and_recopies_rich_image_to_clipboard() {
        let mut rt = make_runtime("");
        let mem = rune::clipboard::memory();
        rt.use_clipboard(&mem);

        let mut ev = KeyEvent::from(Key::Command('v'));
        ev.mods.shift = true;
        rt.key(ev);
        rt.frame(1.0 / 60.0);

        rt.key(KeyEvent::from(Key::Text("image".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.clip_matches.len(), 1);
        assert!(rt.find("clip-preview-image-frame").is_some());

        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.shell_request, Some(Shell::Close));
        let copied_img = mem
            .content()
            .and_then(|c| c.image().cloned())
            .expect("image clip should copy rich PNG image to clipboard");
        assert_eq!(copied_img.size(), (320, 200));
        assert_eq!(
            rt.state.clipboard_history.entries()[0].kind,
            clipboard_history::ClipKind::Image
        );
    }
}
