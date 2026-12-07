//! Declarative Rune UI for OpenCommand — macOS Liquid Glass command palette.

use rune::tok::motion;
use rune::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, Span, SurfaceFit, SystemMaterial, TextStyle,
    Transition, Tx, col, el, icon, rich, row, spacer, text, text_input,
};

use crate::apps::{AppEntry, AppMatch};
use crate::clipboard_history::{
    ClipEntry, ClipKind, format_bytes, now_secs, relative_time_long, relative_time_short,
};
use crate::icons;
use crate::math::MathResult;
use crate::provider::ResultKind;
use crate::state::{OpenCommandState, PANEL_WIDTH, PanelMode};
use crate::theme::{self, Palette};
use crate::updater::UpdateState;

const CORNER_RADIUS: f32 = 20.0;
const INPUT_BAR_HEIGHT: f32 = 58.0;
const ROW_HEIGHT: f32 = 40.0;
const CLIP_ROW_HEIGHT: f32 = 36.0;
const CLIP_BODY_HEIGHT: f32 = 392.0;
const CLIP_LIST_WIDTH: f32 = 282.0;
const FOOTER_HEIGHT: f32 = 32.0;
const MAX_PREVIEW_CHARS: usize = 4000;

pub fn view(s: &OpenCommandState, cx: &mut Cx<OpenCommandState>) -> El {
    let dark = cx.system_dark();
    let p = theme::palette(dark);

    let search_bar = build_search_bar(s, &p);
    let body = match s.mode {
        PanelMode::Launcher => build_results_body(s, &p, dark),
        PanelMode::Clipboard => build_clipboard_body(s, &p),
    };
    let footer = build_footer(s, &p);

    let sheen = el().key("oc-sheen").w_full().h(1.0).fill(p.top_sheen);

    // Inner frosted container layered over native macOS NSGlassEffectView.
    let frost = col()
        .key("oc-frost")
        .w_full()
        .radius(CORNER_RADIUS)
        .continuous_corners()
        .clip_rounded(CORNER_RADIUS)
        .fill(p.frost)
        .border(1.0, p.rim_border)
        .child(sheen)
        .child(search_bar)
        .child(hairline(p.divider))
        .child(body)
        .child(hairline(p.divider))
        .child(footer);

    // Outer Liquid Glass host. No fixed/full height so `App::fit_content_height()` springs cleanly.
    col()
        .key("oc-root")
        .w(PANEL_WIDTH)
        .radius(CORNER_RADIUS)
        .continuous_corners()
        .fill(p.glass_fallback)
        .system_material(SystemMaterial::Glass)
        .child(frost)
}

fn hairline(color: Color) -> El {
    el().w_full().h(0.5).fill(color)
}

fn build_search_bar(s: &OpenCommandState, p: &Palette) -> El {
    let has_query = !s.query.text.is_empty();
    let in_clipboard = s.mode == PanelMode::Clipboard;

    let leading_glyph = if in_clipboard {
        el().key("leading-clipboard")
            .size(28.0, 28.0)
            .radius(8.0)
            .continuous_corners()
            .fill(p.accent_soft)
            .border(1.0, p.accent_border)
            .center()
            .motion(motion::SNAPPY)
            .child(icon(&icons::CLIPBOARD, 15.0).color(p.accent))
    } else if s.results.has_math {
        el().key("leading-math")
            .size(28.0, 28.0)
            .radius(8.0)
            .continuous_corners()
            .fill(p.accent_soft)
            .border(1.0, p.accent_border)
            .center()
            .motion(motion::SNAPPY)
            .child(icon(&icons::EQUALS, 15.0).color(p.accent))
    } else {
        el().key("leading-search")
            .size(28.0, 28.0)
            .center()
            .motion(motion::SNAPPY)
            .child(
                icon(&icons::SEARCH, 19.0)
                    .color(if has_query { p.text } else { p.text_secondary }),
            )
    };

    let placeholder = if in_clipboard {
        "Search clipboard history…"
    } else {
        "Search apps or calculate…"
    };

    let input_style = TextStyle::new(19.0, 440.0).lh(26.0);
    let field = text_input(&s.query, input_style)
        .key("search-input")
        .label(if in_clipboard { "Search clipboard history" } else { "Search apps or calculate" })
        .single_line()
        .grow(1.0)
        .shrink()
        .color(p.text)
        .caret_color(p.accent)
        .placeholder(placeholder, p.placeholder)
        .on_edit(|s: &mut OpenCommandState| &mut s.query)
        .on_input_key(handle_input_key)
        .on_input_change(|s: &mut OpenCommandState, tx: &mut Tx| {
            s.on_query_changed(tx);
        })
        .on_submit(|s: &mut OpenCommandState, tx: &mut Tx| {
            let idx = if s.mode == PanelMode::Clipboard { s.clip_selected } else { s.selected };
            s.activate_index(idx, false, tx);
        });

    let mut trailing = row().gap(6.0).center_y();
    if has_query {
        trailing = trailing.child(
            el().key("clear-query-btn")
                .role("button")
                .label("Clear search")
                .hit()
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(p.clear_bg)
                .hover(p.clear_hover)
                .center()
                .motion(motion::SNAPPY)
                .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| s.clear_query(tx))
                .child(icon(&icons::CLOSE, 12.0).color(p.text_secondary)),
        );
    } else if !in_clipboard {
        trailing = trailing.child(
            row()
                .h(22.0)
                .px(7.5)
                .radius(6.0)
                .continuous_corners()
                .fill(p.kbd_bg)
                .border(1.0, p.kbd_border)
                .center()
                .child(
                    text(s.hotkey_label.clone())
                        .font(TextStyle::new(11.0, 540.0).features("'tnum' 1"))
                        .color(p.kbd_text),
                ),
        );
    }

    let clipboard_btn = if in_clipboard {
        row()
            .key("clipboard-toggle-btn")
            .role("button")
            .label("Back to launcher (⌘⇧V)")
            .hit()
            .h(22.0)
            .px(7.5)
            .gap(3.0)
            .radius(6.0)
            .continuous_corners()
            .fill(p.accent_soft)
            .border(1.0, p.accent_border)
            .hover(p.row_hover)
            .center()
            .motion(motion::SNAPPY)
            .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| s.exit_clipboard_mode(tx))
            .child(icon(&icons::BACK, 11.0).color(p.accent))
            .child(text("Apps").font(TextStyle::new(11.0, 560.0)).color(p.accent))
    } else {
        el().key("clipboard-toggle-btn")
            .role("button")
            .label("Clipboard History (⌘⇧V)")
            .hit()
            .size(26.0, 22.0)
            .radius(6.0)
            .continuous_corners()
            .fill(p.kbd_bg_subtle)
            .border(1.0, p.kbd_border_subtle)
            .hover(p.row_hover)
            .center()
            .motion(motion::SNAPPY)
            .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| s.enter_clipboard_mode("", tx))
            .child(icon(&icons::CLIPBOARD, 13.0).color(p.text_secondary))
    };
    trailing = trailing.child(clipboard_btn);

    row()
        .key("search-bar")
        .w_full()
        .h(INPUT_BAR_HEIGHT)
        .px(18.0)
        .gap(12.0)
        .center_y()
        .window_drag()
        .child(leading_glyph)
        .child(field)
        .child(trailing)
}

fn handle_input_key(s: &mut OpenCommandState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Down => {
            s.move_selection(1, tx);
            true
        }
        Key::Up => {
            s.move_selection(-1, tx);
            true
        }
        Key::Tab => {
            s.move_selection(if ev.mods.shift { -1 } else { 1 }, tx);
            true
        }
        Key::Text(ch) if ev.mods.ctrl && ch.eq_ignore_ascii_case("n") => {
            s.move_selection(1, tx);
            true
        }
        Key::Text(ch) if ev.mods.ctrl && ch.eq_ignore_ascii_case("p") => {
            s.move_selection(-1, tx);
            true
        }
        Key::Escape => {
            if s.mode == PanelMode::Clipboard {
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
        Key::Backspace if s.mode == PanelMode::Clipboard && ev.mods.cmd && ev.mods.shift => {
            s.clear_all_clips(tx);
            true
        }
        Key::Backspace if s.mode == PanelMode::Clipboard && ev.mods.cmd => {
            s.delete_selected_clip(tx);
            true
        }
        Key::Backspace
            if s.mode == PanelMode::Clipboard
                && !ev.mods.cmd
                && !ev.mods.ctrl
                && !ev.mods.alt
                && s.query.text.is_empty() =>
        {
            s.exit_clipboard_mode(tx);
            true
        }
        Key::Enter if ev.mods.cmd => {
            if s.mode == PanelMode::Clipboard {
                s.recopy_clip_at(s.clip_selected, false, tx);
            } else {
                s.activate_index(s.selected, true, tx);
            }
            true
        }
        Key::Command('k') => {
            s.clear_query(tx);
            true
        }
        Key::Command('c') if ev.mods.ctrl => {
            s.reset_position_to_center();
            true
        }
        Key::Command('c') if s.query.selected().is_empty() => {
            let has_items = match s.mode {
                PanelMode::Launcher => !s.results.is_empty(),
                PanelMode::Clipboard => !s.clip_matches.is_empty(),
            };
            if has_items {
                s.copy_selected(tx);
                true
            } else {
                false
            }
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        Key::Command(d @ '1'..='9') => {
            let idx = (*d as u8 - b'1') as usize;
            let count = match s.mode {
                PanelMode::Launcher => s.results.len(),
                PanelMode::Clipboard => s.clip_matches.len(),
            };
            if idx < count {
                s.activate_index(idx, false, tx);
                true
            } else {
                false
            }
        }
        Key::Command('0') => {
            let count = match s.mode {
                PanelMode::Launcher => s.results.len(),
                PanelMode::Clipboard => s.clip_matches.len(),
            };
            if count >= 10 {
                s.activate_index(9, false, tx);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn shortcut_label_for_index(index: usize) -> Option<&'static str> {
    match index {
        0 => Some("⌘1"),
        1 => Some("⌘2"),
        2 => Some("⌘3"),
        3 => Some("⌘4"),
        4 => Some("⌘5"),
        5 => Some("⌘6"),
        6 => Some("⌘7"),
        7 => Some("⌘8"),
        8 => Some("⌘9"),
        9 => Some("⌘0"),
        _ => None,
    }
}

fn build_results_body(s: &OpenCommandState, p: &Palette, dark: bool) -> El {
    let query_empty = s.query.text.trim().is_empty();

    if s.results.is_empty() {
        let msg = if s.indexing && query_empty {
            "Indexing applications…"
        } else {
            "No matching applications or calculation"
        };
        let hint = if s.indexing && query_empty {
            "Scanning /Applications and System Utilities"
        } else {
            "Try an app name like Safari or math like 20% of 1450"
        };
        return col()
            .key("empty-state")
            .w_full()
            .py(28.0)
            .px(20.0)
            .gap(6.0)
            .center()
            .child(icon(&icons::SEARCH, 22.0).color(p.text_tertiary))
            .child(text(msg).font(TextStyle::new(14.0, 520.0)).color(p.text_secondary))
            .child(text(hint).font(TextStyle::new(12.0, 420.0)).color(p.text_tertiary));
    }

    let mut content = col().key("results-list").w_full().px(10.0).py(8.0).gap(2.0);

    let mut inserted_apps_divider = false;
    for (idx, item) in s.results.items.iter().enumerate() {
        let is_selected = idx == s.selected;
        match item {
            ResultKind::Math(math_res) => {
                content = content.child(build_math_hero(math_res, idx, is_selected, s, p));
            }
            ResultKind::ClipboardCommand { count, initial_filter } => {
                content = content.child(build_clipboard_command_row(
                    *count,
                    initial_filter,
                    idx,
                    is_selected,
                    s,
                    p,
                ));
            }
            ResultKind::App(app_match) => {
                if s.results.has_math && !inserted_apps_divider {
                    inserted_apps_divider = true;
                    content = content.child(
                        el().pt(6.0)
                            .w_full()
                            .child(section_header("APPLICATIONS", None, p)),
                    );
                }
                if let Some(app) = s.apps.get(app_match.app_index) {
                    content = content.child(build_app_row(
                        app,
                        app_match,
                        idx,
                        is_selected,
                        s,
                        p,
                        dark,
                    ));
                }
            }
        }
    }

    content
}

fn build_clipboard_command_row(
    count: usize,
    initial_filter: &str,
    index: usize,
    selected: bool,
    s: &OpenCommandState,
    p: &Palette,
) -> El {
    let badge = el()
        .size(26.0, 26.0)
        .radius(6.5)
        .continuous_corners()
        .fill(p.accent_soft)
        .border(1.0, p.accent_border)
        .center()
        .child(icon(&icons::CLIPBOARD, 14.0).color(p.accent));

    let subtitle = if !initial_filter.is_empty() {
        format!("Filter “{initial_filter}”")
    } else if count == 0 {
        "Empty".to_owned()
    } else if count == 1 {
        "1 clip".to_owned()
    } else {
        format!("{count} clips")
    };

    let mut right = row().gap(8.0).center_y().child(
        text(subtitle)
            .font(TextStyle::new(11.5, 450.0).features("'tnum' 1"))
            .color(if selected { p.text_secondary } else { p.text_tertiary }),
    );

    if selected {
        right = right.child(
            el().key("selected-return-hint")
                .size(22.0, 20.0)
                .radius(6.0)
                .continuous_corners()
                .fill(p.kbd_bg)
                .border(1.0, p.kbd_border)
                .center()
                .child(icon(&icons::RETURN, 10.5).color(p.kbd_text)),
        );
    }

    if let Some(shortcut) = shortcut_label_for_index(index) {
        right = right.child(shortcut_badge(shortcut, s.cmd_held, selected, p));
    }

    let mut r = row()
        .key("clipboard-command-row")
        .role("option")
        .label("Clipboard History")
        .focus_selected(selected)
        .hit()
        .w_full()
        .h(ROW_HEIGHT)
        .px(10.0)
        .gap(11.0)
        .radius(10.0)
        .continuous_corners()
        .center_y()
        .motion(motion::SNAPPY)
        .on_press_tx(move |s: &mut OpenCommandState, tx: &mut Tx| {
            s.selected = index;
            s.activate_index(index, false, tx);
        })
        .child(badge)
        .child(
            text("Clipboard History")
                .font(TextStyle::new(14.0, if selected { 540.0 } else { 460.0 }).lh(20.0))
                .color(if selected { p.text } else { p.text.alpha(0.92) }),
        )
        .child(spacer())
        .child(right);

    if selected {
        r = r
            .fill(p.row_selected)
            .border(1.0, p.row_selected_border);
    } else {
        r = r.fill(Color::TRANSPARENT).hover(p.row_hover);
    }
    r
}

fn build_clipboard_body(s: &OpenCommandState, p: &Palette) -> El {
    let entries = s.clipboard_history.entries();
    let now = now_secs();

    if s.clip_matches.is_empty() {
        let is_empty_store = entries.is_empty();
        let heading = if is_empty_store {
            "No clipboard history yet"
        } else {
            "No matching clipboard items"
        };
        let hint = if is_empty_store {
            "Copy text, images, links, code, or hex colors anywhere on your Mac"
        } else {
            "Try another keyword or clear your filter to see all clips"
        };
        return col()
            .key("clipboard-empty-state")
            .w_full()
            .py(56.0)
            .px(24.0)
            .gap(8.0)
            .center()
            .child(
                el().size(42.0, 42.0)
                    .radius(12.0)
                    .continuous_corners()
                    .fill(p.kbd_bg_subtle)
                    .border(1.0, p.kbd_border_subtle)
                    .center()
                    .child(icon(&icons::CLIPBOARD, 20.0).color(p.text_tertiary)),
            )
            .child(text(heading).font(TextStyle::new(14.5, 540.0)).color(p.text_secondary))
            .child(text(hint).font(TextStyle::new(12.0, 430.0)).color(p.text_tertiary));
    }

    let filtering = !s.query.text.trim().is_empty();
    let right_note = if filtering {
        format!("{} / {}", s.clip_matches.len(), entries.len())
    } else {
        "⌘1–0".to_owned()
    };

    let mut list_col = col()
        .key("clip-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(12.0)
        .px(8.0)
        .pb(8.0)
        .gap(2.0);

    for (match_idx, &entry_idx) in s.clip_matches.iter().enumerate() {
        if let Some(entry) = entries.get(entry_idx) {
            let selected = match_idx == s.clip_selected;
            list_col = list_col.child(build_clip_row(entry, match_idx, selected, s, p, now));
        }
    }

    let left_pane = col()
        .key("clip-left-pane")
        .w(CLIP_LIST_WIDTH)
        .h_full()
        .min_h(0.0)
        .child(
            el().w_full()
                .px(6.0)
                .pt(8.0)
                .pb(4.0)
                .child(section_header("RECENT CLIPS", Some(right_note), p)),
        )
        .child(list_col);

    let v_divider = el().w(0.5).h_full().fill(p.divider);

    let right_pane = if let Some(selected_entry) = s.selected_clip() {
        build_clip_preview(selected_entry, s, p, now)
    } else {
        col().grow(1.0).h_full().fill(p.preview_bg)
    };

    row()
        .key("clipboard-split")
        .w_full()
        .h(CLIP_BODY_HEIGHT)
        .child(left_pane)
        .child(v_divider)
        .child(right_pane)
}

fn clip_kind_indicator(entry: &ClipEntry, selected: bool, s: &OpenCommandState, p: &Palette) -> El {
    if entry.kind == ClipKind::Image {
        if let Some(loaded) = s.clip_images.get(&entry.id).filter(|i| i.size().is_some()) {
            return el()
                .size(20.0, 20.0)
                .radius(4.5)
                .continuous_corners()
                .clip_rounded(4.5)
                .border(1.0, p.rim_border)
                .pixels_fit(loaded.pixels(), SurfaceFit::Fill);
        }
        return el()
            .size(20.0, 20.0)
            .radius(4.5)
            .continuous_corners()
            .fill(p.kbd_bg_subtle)
            .border(1.0, p.kbd_border_subtle)
            .center()
            .child(
                icon(&icons::IMAGE, 12.0)
                    .color(if selected { p.accent } else { p.text_tertiary }),
            );
    }

    if let Some(swatch) = entry.parsed_color() {
        return el()
            .size(20.0, 20.0)
            .center()
            .child(
                el().size(13.0, 13.0)
                    .radius(4.0)
                    .continuous_corners()
                    .fill(swatch)
                    .border(1.0, p.rim_border),
            );
    }

    let (glyph, color) = match entry.kind {
        ClipKind::Url => (&icons::LINK, if selected { p.accent } else { p.text_tertiary }),
        ClipKind::Code => (&icons::CODE, if selected { p.accent } else { p.text_tertiary }),
        ClipKind::Color => (&icons::TEXT_DOC, if selected { p.accent } else { p.text_tertiary }),
        ClipKind::Image => (&icons::IMAGE, if selected { p.accent } else { p.text_tertiary }),
        ClipKind::Text => (
            &icons::TEXT_DOC,
            if selected { p.text_secondary } else { p.text_tertiary },
        ),
    };
    el().size(20.0, 20.0).center().child(icon(glyph, 13.0).color(color))
}

fn build_clip_row(
    entry: &ClipEntry,
    match_idx: usize,
    selected: bool,
    s: &OpenCommandState,
    p: &Palette,
    now: u64,
) -> El {
    let preview_style = match entry.kind {
        ClipKind::Color => {
            TextStyle::new(12.5, if selected { 560.0 } else { 460.0 }).mono().lh(18.0)
        }
        _ => TextStyle::new(13.0, if selected { 530.0 } else { 440.0 }).lh(18.0),
    };

    let trailing = if (s.cmd_held || selected)
        && let Some(sc) = shortcut_label_for_index(match_idx)
    {
        shortcut_badge(sc, s.cmd_held, selected, p)
    } else {
        text(relative_time_short(entry.copied_at, now))
            .font(TextStyle::new(10.5, 480.0).features("'tnum' 1"))
            .color(p.text_tertiary)
    };

    let mut r = row()
        .key(format!("clip-row-{}", entry.id))
        .role("option")
        .label(entry.preview.clone())
        .focus_selected(selected)
        .hit()
        .w_full()
        .h(CLIP_ROW_HEIGHT)
        .px(8.0)
        .gap(8.0)
        .radius(8.5)
        .continuous_corners()
        .center_y()
        .motion(motion::SNAPPY)
        .on_press_tx(move |s: &mut OpenCommandState, tx: &mut Tx| {
            if s.clip_selected == match_idx {
                s.recopy_clip_at(match_idx, true, tx);
            } else {
                s.clip_selected = match_idx;
                s.copy_toast = crate::state::CopyToast::Idle;
                s.ensure_visible_clip_images(tx.scale(), false);
                tx.haptic(rune::Haptic::Selection);
            }
        })
        .child(clip_kind_indicator(entry, selected, s, p))
        .child(
            text(entry.preview.clone())
                .truncate()
                .grow(1.0)
                .shrink()
                .font(preview_style)
                .color(if selected { p.text } else { p.text.alpha(0.90) }),
        )
        .child(trailing);

    if selected {
        r = r
            .fill(p.row_selected)
            .border(1.0, p.row_selected_border);
    } else {
        r = r.fill(Color::TRANSPARENT).hover(p.row_hover);
    }
    r
}

fn build_clip_preview(entry: &ClipEntry, s: &OpenCommandState, p: &Palette, now: u64) -> El {
    let copied = s.is_copied_showing();

    let kind_icon = match entry.kind {
        ClipKind::Url => &icons::LINK,
        ClipKind::Code => &icons::CODE,
        ClipKind::Image => &icons::IMAGE,
        ClipKind::Color | ClipKind::Text => &icons::TEXT_DOC,
    };

    let mut kind_pill = row()
        .h(21.0)
        .px(7.5)
        .gap(5.0)
        .radius(6.0)
        .continuous_corners()
        .fill(p.kbd_bg)
        .border(1.0, p.kbd_border)
        .center_y();
    if let Some(swatch) = entry.parsed_color() {
        kind_pill = kind_pill.child(
            el().size(9.0, 9.0)
                .radius(2.5)
                .fill(swatch)
                .border(1.0, p.rim_border),
        );
    } else {
        kind_pill = kind_pill.child(icon(kind_icon, 11.0).color(p.text_secondary));
    }
    kind_pill = kind_pill.child(
        text(entry.kind.label())
            .font(TextStyle::new(11.0, 540.0))
            .color(p.text_secondary),
    );

    let copy_btn = if copied {
        row()
            .key("clip-copy-btn")
            .h(24.0)
            .px(9.5)
            .gap(4.5)
            .radius(7.0)
            .continuous_corners()
            .fill(p.success_soft)
            .center_y()
            .transition(Transition::opacity().combined(Transition::scale(0.95)))
            .child(icon(&icons::CHECK, 11.5).color(p.success))
            .child(
                text(s.toast_label().unwrap_or("Copied"))
                    .font(TextStyle::new(11.5, 620.0))
                    .color(p.success),
            )
    } else {
        row()
            .key("clip-copy-btn")
            .role("button")
            .label("Copy clip to clipboard")
            .hit()
            .h(24.0)
            .px(9.5)
            .gap(5.0)
            .radius(7.0)
            .continuous_corners()
            .fill(p.accent_soft)
            .border(1.0, p.accent_border)
            .hover(p.row_hover)
            .center_y()
            .motion(motion::SNAPPY)
            .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| {
                s.recopy_clip_at(s.clip_selected, true, tx);
            })
            .child(icon(&icons::COPY, 11.5).color(p.accent))
            .child(text("Copy").font(TextStyle::new(11.5, 600.0)).color(p.accent))
    };

    let header = row()
        .w_full()
        .px(16.0)
        .pt(12.0)
        .pb(8.0)
        .gap(8.0)
        .center_y()
        .child(kind_pill)
        .child(spacer())
        .child(copy_btn);

    let preview_body = if entry.kind == ClipKind::Image {
        let image_content =
            if let Some(loaded) = s.clip_images.get(&entry.id).filter(|i| i.size().is_some()) {
                el().key("clip-preview-image")
                    .w_full()
                    .h_full()
                    .pixels_fit(loaded.pixels(), SurfaceFit::Fit)
            } else {
                col()
                    .gap(6.0)
                    .center()
                    .child(icon(&icons::IMAGE, 24.0).color(p.text_tertiary))
                    .child(
                        text("Loading image…")
                            .font(TextStyle::new(12.0, 460.0))
                            .color(p.text_tertiary),
                    )
            };

        col()
            .key("clip-preview-image-frame")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(16.0)
            .pt(4.0)
            .pb(14.0)
            .child(
                el().w_full()
                    .h_full()
                    .radius(10.0)
                    .continuous_corners()
                    .clip_rounded(10.0)
                    .fill(p.kbd_bg_subtle)
                    .border(1.0, p.divider)
                    .px(10.0)
                    .py(10.0)
                    .center()
                    .child(image_content),
            )
    } else {
        let mut body = col()
            .key("clip-preview-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .scroll_edge_fade(12.0)
            .px(16.0)
            .pt(4.0)
            .pb(14.0)
            .gap(12.0);

        if let Some(swatch) = entry.parsed_color() {
            body = body.child(
                el().key("clip-color-banner")
                    .w_full()
                    .h(68.0)
                    .radius(10.0)
                    .continuous_corners()
                    .fill(swatch)
                    .border(1.0, p.rim_border),
            );
        }

        let (display_text, was_trimmed) = truncate_preview_text(&entry.text);
        let (body_style, body_color) = match entry.kind {
            ClipKind::Code => (TextStyle::new(12.5, 440.0).mono().lh(19.5), p.text),
            ClipKind::Color => (TextStyle::new(15.0, 560.0).mono().lh(22.0), p.text),
            ClipKind::Url => (TextStyle::new(13.0, 460.0).lh(20.0), p.accent),
            ClipKind::Image | ClipKind::Text => (TextStyle::new(13.5, 430.0).lh(20.5), p.text),
        };

        body = body.child(
            text(display_text)
                .key("clip-preview-text")
                .w_full()
                .wrap_anywhere()
                .font(body_style)
                .color(body_color),
        );

        if was_trimmed {
            body = body.child(
                text("Preview truncated — full clip will be copied")
                    .font(TextStyle::new(11.0, 460.0).italic())
                    .color(p.text_tertiary),
            );
        }
        body
    };

    let time_str = relative_time_long(entry.copied_at, now);
    let source_str = match entry.source_app.as_deref() {
        Some(app) => format!("Copied from {app} · {time_str}"),
        None => format!("Copied {time_str}"),
    };
    let stats_str = if entry.kind == ClipKind::Image {
        format!(
            "{} × {} · {}",
            entry.image_width,
            entry.image_height,
            format_bytes(entry.image_bytes)
        )
    } else if entry.line_count > 1 {
        format!("{} chars · {} lines", entry.char_count, entry.line_count)
    } else {
        format!("{} chars", entry.char_count)
    };

    let meta_bar = row()
        .w_full()
        .px(16.0)
        .py(9.0)
        .gap(10.0)
        .center_y()
        .child(
            text(source_str)
                .truncate()
                .grow(1.0)
                .shrink()
                .font(TextStyle::new(11.0, 460.0))
                .color(p.text_tertiary),
        )
        .child(
            text(stats_str)
                .font(TextStyle::new(11.0, 480.0).features("'tnum' 1"))
                .color(p.text_tertiary),
        );

    col()
        .key("clip-preview-pane")
        .grow(1.0)
        .shrink()
        .h_full()
        .min_h(0.0)
        .fill(p.preview_bg)
        .child(header)
        .child(preview_body)
        .child(hairline(p.divider))
        .child(meta_bar)
}

fn truncate_preview_text(s: &str) -> (String, bool) {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(MAX_PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        (format!("{collected}…"), true)
    } else {
        (collected, false)
    }
}

fn section_header(title: &'static str, right_note: Option<String>, p: &Palette) -> El {
    let mut r = row()
        .w_full()
        .px(10.0)
        .pt(2.0)
        .pb(4.0)
        .center_y()
        .window_drag()
        .child(
            text(title)
                .font(TextStyle::new(10.5, 650.0).tracking(0.8))
                .color(p.text_tertiary),
        );
    if let Some(note) = right_note {
        r = r.child(spacer()).child(
            text(note)
                .font(TextStyle::new(10.5, 480.0))
                .color(p.text_tertiary),
        );
    }
    r
}

fn build_math_hero(
    res: &MathResult,
    index: usize,
    selected: bool,
    s: &OpenCommandState,
    p: &Palette,
) -> El {
    let copied = s.is_copied_showing();

    let answer_size = if res.display.len() > 16 {
        22.0
    } else if res.display.len() > 12 {
        26.0
    } else {
        32.0
    };

    let detail_pill = if copied {
        row()
            .key("math-copied-pill")
            .h(22.0)
            .px(8.0)
            .gap(4.0)
            .radius(7.0)
            .continuous_corners()
            .fill(p.success_soft)
            .center_y()
            .transition(Transition::opacity().combined(Transition::scale(0.95)))
            .child(icon(&icons::CHECK, 11.0).color(p.success))
            .child(
                text(s.toast_label().unwrap_or("Copied"))
                    .font(TextStyle::new(11.0, 620.0))
                    .color(p.success),
            )
    } else {
        row()
            .key("math-detail-pill")
            .h(22.0)
            .px(8.0)
            .gap(5.0)
            .radius(7.0)
            .continuous_corners()
            .fill(p.kbd_bg)
            .border(1.0, p.kbd_border)
            .center_y()
            .child(
                text(res.detail.clone())
                    .font(TextStyle::new(11.0, 540.0).features("'tnum' 1"))
                    .color(p.text_secondary),
            )
    };

    let left_col = col()
        .grow(1.0)
        .shrink()
        .gap(7.0)
        .child(
            text(res.expression.clone())
                .truncate()
                .font(TextStyle::new(13.5, 480.0))
                .color(p.text_secondary),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(detail_pill)
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(
                            icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.0)
                                .color(p.text_tertiary),
                        )
                        .child(
                            text(if copied {
                                "Ready to paste"
                            } else if selected {
                                "Return to copy"
                            } else {
                                "Click to copy"
                            })
                            .font(TextStyle::new(11.0, 450.0))
                            .color(p.text_tertiary),
                        ),
                ),
        );

    let answer_col = col().items_end().gap(2.0).child(
        text(res.display.clone())
            .key("math-answer")
            .font(
                TextStyle::new(answer_size, 640.0)
                    .lh(answer_size * 1.1)
                    .tracking(-0.6)
                    .features("'tnum' 1"),
            )
            .color(if copied { p.success } else { p.text }),
    );

    let mut card = row()
        .key("math-hero")
        .role("option")
        .label(format!("{} equals {}", res.expression, res.display))
        .focus_selected(selected)
        .hit()
        .w_full()
        .h(88.0)
        .px(18.0)
        .gap(16.0)
        .radius(14.0)
        .continuous_corners()
        .center_y()
        .motion(motion::SNAPPY)
        .on_press_tx(move |s: &mut OpenCommandState, tx: &mut Tx| {
            s.selected = index;
            s.activate_index(index, false, tx);
        })
        .child(left_col)
        .child(answer_col);

    if selected {
        card = card
            .gradient(p.math_card_top, p.math_card_bottom)
            .border(1.0, p.accent_border);
    } else {
        card = card
            .fill(p.math_card_idle)
            .hover(p.row_hover)
            .border(1.0, p.divider);
    }
    card
}

fn build_app_row(
    app: &AppEntry,
    app_match: &AppMatch,
    index: usize,
    selected: bool,
    s: &OpenCommandState,
    p: &Palette,
    dark: bool,
) -> El {
    let app_icon = render_app_icon(s.icons.get(&app.icon_path), &app.name, dark);
    let title = render_highlighted_name(&app.name, &app_match.matched_indices, selected, p);

    let mut right = row().gap(8.0).center_y();

    if let Some(insight) = app_match.prediction.as_ref() {
        let mut reason_el = row().gap(5.0).center_y();
        if insight.is_workflow {
            reason_el = reason_el.child(
                el().size(5.0, 5.0)
                    .radius(2.5)
                    .fill(if selected { p.accent } else { p.meter_fill_soft }),
            );
        }
        reason_el = reason_el.child(
            text(insight.reason.clone())
                .font(TextStyle::new(11.5, if insight.is_workflow && selected { 520.0 } else { 450.0 }))
                .color(if selected {
                    p.text_secondary
                } else {
                    p.text_tertiary
                }),
        );

        let bar_track_w = 44.0_f32;
        let fill_w = (bar_track_w * insight.bar_fill).round().clamp(3.0, bar_track_w);
        let bar_color = if selected || index == 0 {
            p.meter_fill_strong
        } else {
            p.meter_fill_soft
        };

        let meter = row()
            .w(bar_track_w)
            .h(4.0)
            .radius(2.0)
            .fill(p.meter_track)
            .child(el().w(fill_w).h(4.0).radius(2.0).fill(bar_color));

        let pct = row().w(29.0).center_y().child(spacer()).child(
            text(format!("{}%", insight.percent))
                .font(TextStyle::new(11.0, if selected || index == 0 { 600.0 } else { 500.0 }).features("'tnum' 1"))
                .color(if selected {
                    p.accent
                } else if index == 0 {
                    p.text_secondary
                } else {
                    p.text_tertiary
                }),
        );

        right = right
            .child(reason_el)
            .child(row().gap(6.0).center_y().child(meter).child(pct));
    } else {
        right = right.child(
            text(app.category.label())
                .font(TextStyle::new(11.5, 450.0))
                .color(if selected { p.text_secondary } else { p.text_tertiary }),
        );
    }

    // Reserve a steady 22pt slot for the Return keycap so prediction bars & percentages never shift
    // horizontally as you move selection up and down the list.
    if selected {
        right = right.child(
            el().key("selected-return-hint")
                .size(22.0, 20.0)
                .radius(6.0)
                .continuous_corners()
                .fill(p.kbd_bg)
                .border(1.0, p.kbd_border)
                .center()
                .child(icon(&icons::RETURN, 10.5).color(p.kbd_text)),
        );
    } else if app_match.prediction.is_some() || s.query.text.trim().is_empty() {
        right = right.child(el().size(22.0, 20.0));
    }

    if let Some(shortcut) = shortcut_label_for_index(index) {
        right = right.child(shortcut_badge(shortcut, s.cmd_held, selected, p));
    }

    let mut r = row()
        .key(format!("app-row-{}", app.id))
        .role("option")
        .label(app.name.clone())
        .focus_selected(selected)
        .hit()
        .w_full()
        .h(ROW_HEIGHT)
        .px(10.0)
        .gap(11.0)
        .radius(10.0)
        .continuous_corners()
        .center_y()
        .motion(motion::SNAPPY)
        .on_press_tx(move |s: &mut OpenCommandState, tx: &mut Tx| {
            s.selected = index;
            s.activate_index(index, false, tx);
        })
        .child(app_icon)
        .child(title)
        .child(spacer())
        .child(right);

    if selected {
        r = r
            .fill(p.row_selected)
            .border(1.0, p.row_selected_border);
    } else {
        r = r.fill(Color::TRANSPARENT).hover(p.row_hover);
    }
    r
}

fn shortcut_badge(keys: &'static str, cmd_held: bool, selected: bool, p: &Palette) -> El {
    let (bg, border, fg) = if cmd_held {
        (p.accent_soft, p.accent_border, p.accent)
    } else if selected {
        (p.kbd_bg, p.kbd_border, p.kbd_text)
    } else {
        (p.kbd_bg_subtle, p.kbd_border_subtle, p.text_tertiary)
    };
    row()
        .h(19.0)
        .w(27.0)
        .radius(5.5)
        .continuous_corners()
        .fill(bg)
        .border(1.0, border)
        .center()
        .motion(motion::SNAPPY)
        .child(
            text(keys)
                .font(TextStyle::new(10.5, if cmd_held { 640.0 } else { 540.0 }).features("'tnum' 1"))
                .color(fg),
        )
}

fn render_app_icon(img: Option<&rune::Image>, name: &str, dark: bool) -> El {
    if let Some(loaded) = img.filter(|i| i.size().is_some()) {
        return el()
            .size(26.0, 26.0)
            .pixels_fit(loaded.pixels(), SurfaceFit::Fit);
    }
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "•".to_owned());
    let (bg, fg) = theme::monogram_tint(name, dark);
    el().size(26.0, 26.0)
        .radius(6.5)
        .continuous_corners()
        .fill(bg)
        .center()
        .child(text(initial).font(TextStyle::new(12.5, 680.0)).color(fg))
}

fn render_highlighted_name(
    name: &str,
    matched_char_indices: &[usize],
    selected: bool,
    p: &Palette,
) -> El {
    let base_style = TextStyle::new(14.0, if selected { 540.0 } else { 460.0 }).lh(20.0);
    let base_color = if selected { p.text } else { p.text.alpha(0.92) };

    if matched_char_indices.is_empty() {
        return text(name.to_owned())
            .truncate()
            .font(base_style)
            .color(base_color);
    }

    let char_byte_ranges: Vec<(usize, usize)> = name
        .char_indices()
        .map(|(start, ch)| (start, start + ch.len_utf8()))
        .collect();

    let mut spans: Vec<Span> = Vec::new();
    let mut cur_start: Option<usize> = None;
    let mut cur_end: usize = 0;

    for &ci in matched_char_indices {
        let Some(&(b_start, b_end)) = char_byte_ranges.get(ci) else {
            continue;
        };
        match cur_start {
            Some(_) if b_start == cur_end => {
                cur_end = b_end;
            }
            Some(s) => {
                spans.push(Span::new(s, cur_end).weight(700.0).color(p.accent));
                cur_start = Some(b_start);
                cur_end = b_end;
            }
            None => {
                cur_start = Some(b_start);
                cur_end = b_end;
            }
        }
    }
    if let Some(s) = cur_start {
        spans.push(Span::new(s, cur_end).weight(700.0).color(p.accent));
    }

    rich(name.to_owned(), spans)
        .truncate()
        .font(base_style)
        .color(base_color)
}

fn build_footer(s: &OpenCommandState, p: &Palette) -> El {
    let left_status = if let Some(toast) = s.toast_label() {
        row()
            .gap(6.0)
            .center_y()
            .child(icon(&icons::CHECK, 12.0).color(p.success))
            .child(
                text(format!("{toast} to clipboard"))
                    .font(TextStyle::new(11.5, 560.0))
                    .color(p.success),
            )
    } else if let UpdateState::Ready { version, .. } = &s.update_state {
        row()
            .key("footer-update-btn")
            .role("button")
            .label(format!("Restart to update to v{version}"))
            .hit()
            .h(20.0)
            .px(8.0)
            .gap(5.0)
            .radius(6.0)
            .continuous_corners()
            .fill(p.success_soft)
            .hover(p.row_hover)
            .center_y()
            .motion(motion::SNAPPY)
            .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| s.trigger_update_action(tx))
            .child(el().size(6.0, 6.0).radius(3.0).fill(p.success))
            .child(
                text(format!("Update v{version} · Restart"))
                    .font(TextStyle::new(11.0, 580.0))
                    .color(p.success),
            )
    } else if let UpdateState::Available { version, .. } = &s.update_state {
        row()
            .key("footer-update-btn")
            .role("button")
            .label(format!("Download OpenCommand v{version}"))
            .hit()
            .h(20.0)
            .px(8.0)
            .gap(5.0)
            .radius(6.0)
            .continuous_corners()
            .fill(p.accent_soft)
            .border(1.0, p.accent_border)
            .hover(p.row_hover)
            .center_y()
            .motion(motion::SNAPPY)
            .on_press_tx(|s: &mut OpenCommandState, tx: &mut Tx| s.trigger_update_action(tx))
            .child(
                text(format!("v{version} available"))
                    .font(TextStyle::new(11.0, 560.0))
                    .color(p.accent),
            )
    } else if s.mode == PanelMode::Clipboard {
        let total = s.clipboard_history.len();
        let shown = s.clip_matches.len();
        let label = if !s.query.text.trim().is_empty() && shown != total {
            format!("{shown} of {total} clips")
        } else if total == 1 {
            "1 clip".to_owned()
        } else {
            format!("{total} clips")
        };
        row()
            .center_y()
            .child(text(label).font(TextStyle::new(11.5, 480.0).features("'tnum' 1")).color(p.text_tertiary))
    } else {
        let label = if s.indexing {
            "Indexing apps…".to_owned()
        } else if s.results.has_math && s.selected == 0 {
            "Instant Calculator".to_owned()
        } else {
            format!("{} apps", s.apps.len())
        };
        row()
            .center_y()
            .child(text(label).font(TextStyle::new(11.5, 480.0)).color(p.text_tertiary))
    };

    let hints = if s.mode == PanelMode::Clipboard {
        if s.clip_matches.is_empty() {
            row()
                .gap(12.0)
                .center_y()
                .child(hint_pair("⌘⇧V", "Apps", p))
                .child(hint_pair("Esc", "Back", p))
        } else {
            row()
                .gap(12.0)
                .center_y()
                .child(hint_return(false, "Copy", p))
                .child(hint_pair("⌘C", "Keep", p))
                .child(hint_pair("⌘⌫", "Delete", p))
                .child(hint_pair("Esc", "Back", p))
        }
    } else {
        match s.results.items.get(s.selected) {
            Some(ResultKind::Math(_)) => row()
                .gap(12.0)
                .center_y()
                .child(hint_return(false, "Copy", p))
                .child(hint_pair("⌘C", "Copy & Keep", p))
                .child(hint_pair("Esc", "Close", p)),
            Some(ResultKind::ClipboardCommand { .. }) => row()
                .gap(12.0)
                .center_y()
                .child(hint_return(false, "Open Clipboard", p))
                .child(hint_pair("⌘⇧V", "Toggle", p))
                .child(hint_pair("Esc", "Close", p)),
            Some(ResultKind::App(_)) => row()
                .gap(12.0)
                .center_y()
                .child(hint_return(false, "Open", p))
                .child(hint_return(true, "Reveal", p))
                .child(hint_pair("Esc", "Close", p)),
            None => row().gap(12.0).center_y().child(hint_pair("Esc", "Close", p)),
        }
    };

    row()
        .key("oc-footer")
        .w_full()
        .h(FOOTER_HEIGHT)
        .px(16.0)
        .center_y()
        .fill(p.footer_bg)
        .window_drag()
        .child(left_status)
        .child(spacer())
        .child(hints)
}

fn hint_return(with_cmd: bool, label: &'static str, p: &Palette) -> El {
    let mut cap = row()
        .h(19.0)
        .px(5.5)
        .gap(2.5)
        .radius(5.0)
        .continuous_corners()
        .fill(p.kbd_bg)
        .border(1.0, p.kbd_border)
        .center();
    if with_cmd {
        cap = cap.child(text("⌘").font(TextStyle::new(10.5, 560.0)).color(p.kbd_text));
    }
    cap = cap.child(icon(&icons::RETURN, 10.5).color(p.kbd_text));
    row()
        .gap(5.0)
        .center_y()
        .child(cap)
        .child(text(label).font(TextStyle::new(11.0, 460.0)).color(p.text_tertiary))
}

fn hint_pair(keys: &str, label: &'static str, p: &Palette) -> El {
    row()
        .gap(5.0)
        .center_y()
        .child(kbd_pill(keys, p))
        .child(text(label).font(TextStyle::new(11.0, 460.0)).color(p.text_tertiary))
}

fn kbd_pill(keys: &str, p: &Palette) -> El {
    row()
        .h(19.0)
        .px(5.5)
        .radius(5.0)
        .continuous_corners()
        .fill(p.kbd_bg)
        .border(1.0, p.kbd_border)
        .center()
        .child(
            text(keys.to_owned())
                .font(TextStyle::new(10.5, 560.0).features("'tnum' 1"))
                .color(p.kbd_text),
        )
}
