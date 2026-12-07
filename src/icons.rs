//! Crisp vector SVG icons for OpenCommand's UI and a 2× macOS menu bar template icon.

use rune::{Icon, TrayIcon};

/// Minimalist SF-inspired magnifying glass.
pub static SEARCH: Icon = Icon {
    name: "oc-search",
    view: 24.0,
    body: r#"<circle cx="10.75" cy="10.75" r="6.75" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M15.75 15.75L20.5 20.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

/// Equals emblem shown when a math expression evaluates live.
pub static EQUALS: Icon = Icon {
    name: "oc-equals",
    view: 24.0,
    body: r#"<path d="M5.5 9.25H18.5M5.5 14.75H18.5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>"#,
};

/// Clear query (`×`) glyph.
pub static CLOSE: Icon = Icon {
    name: "oc-close",
    view: 24.0,
    body: r#"<path d="M7.5 7.5L16.5 16.5M16.5 7.5L7.5 16.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

/// Checkmark glyph for copy confirmation.
pub static CHECK: Icon = Icon {
    name: "oc-check",
    view: 24.0,
    body: r#"<path d="M5.5 12.5L10 17L18.5 7.5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Return / enter arrow glyph.
pub static RETURN: Icon = Icon {
    name: "oc-return",
    view: 24.0,
    body: r#"<path d="M18 6V12.5C18 13.88 16.88 15 15.5 15H6.5M6.5 15L10 11.5M6.5 15L10 18.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Copy sheets glyph.
pub static COPY: Icon = Icon {
    name: "oc-copy",
    view: 24.0,
    body: r#"<rect x="9" y="9" width="10.5" height="10.5" rx="2.2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M6.5 15H5.7C4.76 15 4 14.24 4 13.3V5.7C4 4.76 4.76 4 5.7 4H13.3C14.24 4 15 4.76 15 5.7V6.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

/// Minimalist clipboard outline for Clipboard History toggle and header.
pub static CLIPBOARD: Icon = Icon {
    name: "oc-clipboard",
    view: 24.0,
    body: r#"<rect x="8.5" y="3.5" width="7" height="3.2" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M8.5 5.2H6.7C5.76 5.2 5 5.96 5 6.9V18.3C5 19.24 5.76 20 6.7 20H17.3C18.24 20 19 19.24 19 18.3V6.9C19 5.96 18.24 5.2 17.3 5.2H15.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/><path d="M9 11.2H15M9 15H13.2" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>"#,
};

/// Chain link glyph for copied URLs.
pub static LINK: Icon = Icon {
    name: "oc-link",
    view: 24.0,
    body: r#"<path d="M10.2 13.8L13.8 10.2" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round"/><path d="M10.5 16.5L8.7 18.3C7.3 19.7 5.0 19.7 3.6 18.3C2.2 16.9 2.2 14.6 3.6 13.2L5.4 11.4" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round"/><path d="M13.5 7.5L15.3 5.7C16.7 4.3 19.0 4.3 20.4 5.7C21.8 7.1 21.8 9.4 20.4 10.8L18.6 12.6" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round"/>"#,
};

/// Code angle brackets glyph for copied snippets and terminal commands.
pub static CODE: Icon = Icon {
    name: "oc-code",
    view: 24.0,
    body: r#"<path d="M8.5 8L4.5 12L8.5 16M15.5 8L19.5 12L15.5 16M13.3 6.5L10.7 17.5" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Clean lines glyph for plain text clips.
pub static TEXT_DOC: Icon = Icon {
    name: "oc-text-doc",
    view: 24.0,
    body: r#"<path d="M5 7.5H19M5 12H16.5M5 16.5H13" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round"/>"#,
};

/// Minimalist photo frame glyph for image clips.
pub static IMAGE: Icon = Icon {
    name: "oc-image",
    view: 24.0,
    body: r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.6" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="9" cy="9.5" r="1.4" fill="currentColor"/><path d="M4.5 16.8L9.2 12.2C9.7 11.7 10.5 11.7 11 12.2L13.6 14.8L15.4 13C15.9 12.5 16.7 12.5 17.2 13L19.8 15.6" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Compact back chevron for leaving Clipboard History mode.
pub static BACK: Icon = Icon {
    name: "oc-back",
    view: 24.0,
    body: r#"<path d="M14.5 6.5L9 12L14.5 17.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Generates a crisp 2× (36×36 px @ 18×18 pt) macOS template image of a minimalist
/// spotlight magnifying lens for `NSStatusBar`.
pub fn macos_tray_icon() -> TrayIcon {
    const SIZE: u32 = 36;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];

    // Lens center slightly upper-left, handle extending to lower-right.
    let cx = 15.5_f32;
    let cy = 15.5_f32;
    let radius = 8.6_f32;
    let stroke = 1.65_f32;
    let hx0 = 21.8_f32;
    let hy0 = 21.8_f32;
    let hx1 = 29.0_f32;
    let hy1 = 29.0_f32;
    let hdx = hx1 - hx0;
    let hdy = hy1 - hy0;
    let hlen2 = hdx * hdx + hdy * hdy;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;

            let dist_ring = ((px - cx).hypot(py - cy) - radius).abs();
            let ring_alpha = (stroke - dist_ring + 0.6).clamp(0.0, 1.0);

            let t = (((px - hx0) * hdx + (py - hy0) * hdy) / hlen2).clamp(0.0, 1.0);
            let dist_handle = (px - (hx0 + t * hdx)).hypot(py - (hy0 + t * hdy));
            let handle_alpha = (stroke - dist_handle + 0.6).clamp(0.0, 1.0);

            let alpha = (ring_alpha.max(handle_alpha) * 255.0).round() as u8;
            let idx = ((y * SIZE + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, alpha]);
        }
    }

    TrayIcon::rgba(SIZE, SIZE, pixels)
        .point_size(18.0, 18.0)
        .template(true)
}
