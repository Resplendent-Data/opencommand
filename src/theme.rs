//! Perceptual OKLCH color system for OpenCommand's Liquid Glass dark and light modes.

use rune::{Color, oklch, oklcha};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Fallback fill behind `SystemMaterial::Glass` (skipped when live native glass is active;
    /// used in headless PNG snapshots).
    pub glass_fallback: Color,
    /// Translucent frost layered over native macOS Liquid Glass for crisp legibility on any wallpaper.
    pub frost: Color,
    /// Subtle vertical sheen gradient at the top of the panel.
    pub top_sheen: Color,
    /// Precision outer inner-rim hairline border.
    pub rim_border: Color,
    /// Hairline divider between search input, results, and footer.
    pub divider: Color,
    /// Primary luminous text.
    pub text: Color,
    /// Secondary descriptive text.
    pub text_secondary: Color,
    /// Tertiary quiet labels (categories, metadata).
    pub text_tertiary: Color,
    /// Placeholder ink inside the search field.
    pub placeholder: Color,
    /// Signature accent (crisp icy azure-indigo).
    pub accent: Color,
    /// Soft accent wash for math badge and selected accents.
    pub accent_soft: Color,
    /// Accent border tint.
    pub accent_border: Color,
    /// Emerald success tint for copy confirmation.
    pub success: Color,
    /// Soft emerald pill background.
    pub success_soft: Color,
    /// Selected row pill background.
    pub row_selected: Color,
    /// Selected row delicate edge highlight.
    pub row_selected_border: Color,
    /// Hovered row subtle background.
    pub row_hover: Color,
    /// Math hero card top gradient stop.
    pub math_card_top: Color,
    /// Math hero card bottom gradient stop.
    pub math_card_bottom: Color,
    /// Math hero card unselected fill.
    pub math_card_idle: Color,
    /// Keycap badge fill & subtle unselected variant.
    pub kbd_bg: Color,
    pub kbd_bg_subtle: Color,
    /// Keycap badge border & subtle unselected variant.
    pub kbd_border: Color,
    pub kbd_border_subtle: Color,
    /// Keycap glyph ink.
    pub kbd_text: Color,
    /// Footer floor tint.
    pub footer_bg: Color,
    /// Subtle tint for the Clipboard History detail preview pane.
    pub preview_bg: Color,
    /// Inline prediction likelihood bar track & stepped fills.
    pub meter_track: Color,
    pub meter_fill_strong: Color,
    pub meter_fill_soft: Color,
    /// Clear button fill & hover fill.
    pub clear_bg: Color,
    pub clear_hover: Color,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            glass_fallback: oklch(0.145, 0.011, 258.0),
            frost: oklcha(0.155, 0.010, 260.0, 0.72),
            top_sheen: oklcha(1.0, 0.0, 0.0, 0.035),
            rim_border: oklcha(1.0, 0.0, 0.0, 0.12),
            divider: oklcha(1.0, 0.0, 0.0, 0.075),
            text: oklch(0.965, 0.004, 255.0),
            text_secondary: oklch(0.71, 0.010, 258.0),
            text_tertiary: oklch(0.54, 0.009, 258.0),
            placeholder: oklcha(0.82, 0.008, 258.0, 0.42),
            accent: oklch(0.76, 0.145, 245.0),
            accent_soft: oklcha(0.72, 0.15, 248.0, 0.16),
            accent_border: oklcha(0.78, 0.14, 245.0, 0.34),
            success: oklch(0.78, 0.15, 155.0),
            success_soft: oklcha(0.72, 0.15, 155.0, 0.18),
            row_selected: oklcha(1.0, 0.0, 0.0, 0.105),
            row_selected_border: oklcha(1.0, 0.0, 0.0, 0.11),
            row_hover: oklcha(1.0, 0.0, 0.0, 0.05),
            math_card_top: oklcha(0.74, 0.13, 248.0, 0.14),
            math_card_bottom: oklcha(0.64, 0.10, 258.0, 0.075),
            math_card_idle: oklcha(1.0, 0.0, 0.0, 0.045),
            kbd_bg: oklcha(1.0, 0.0, 0.0, 0.075),
            kbd_bg_subtle: oklcha(1.0, 0.0, 0.0, 0.042),
            kbd_border: oklcha(1.0, 0.0, 0.0, 0.12),
            kbd_border_subtle: oklcha(1.0, 0.0, 0.0, 0.075),
            kbd_text: oklch(0.78, 0.008, 258.0),
            footer_bg: oklcha(0.0, 0.0, 0.0, 0.14),
            preview_bg: oklcha(0.0, 0.0, 0.0, 0.09),
            meter_track: oklcha(1.0, 0.0, 0.0, 0.085),
            meter_fill_strong: oklch(0.76, 0.145, 245.0),
            meter_fill_soft: oklcha(0.74, 0.12, 245.0, 0.58),
            clear_bg: oklcha(1.0, 0.0, 0.0, 0.08),
            clear_hover: oklcha(1.0, 0.0, 0.0, 0.15),
        }
    } else {
        Palette {
            glass_fallback: oklch(0.965, 0.005, 255.0),
            frost: oklcha(0.985, 0.003, 255.0, 0.76),
            top_sheen: oklcha(1.0, 0.0, 0.0, 0.45),
            rim_border: oklcha(0.0, 0.0, 0.0, 0.09),
            divider: oklcha(0.0, 0.0, 0.0, 0.075),
            text: oklch(0.18, 0.010, 258.0),
            text_secondary: oklch(0.45, 0.012, 258.0),
            text_tertiary: oklch(0.58, 0.010, 258.0),
            placeholder: oklcha(0.32, 0.010, 258.0, 0.42),
            accent: oklch(0.54, 0.18, 252.0),
            accent_soft: oklcha(0.56, 0.17, 252.0, 0.12),
            accent_border: oklcha(0.56, 0.17, 252.0, 0.28),
            success: oklch(0.52, 0.16, 152.0),
            success_soft: oklcha(0.56, 0.15, 152.0, 0.13),
            row_selected: oklcha(0.54, 0.16, 252.0, 0.115),
            row_selected_border: oklcha(0.54, 0.16, 252.0, 0.18),
            row_hover: oklcha(0.0, 0.0, 0.0, 0.045),
            math_card_top: oklcha(0.58, 0.15, 252.0, 0.10),
            math_card_bottom: oklcha(0.62, 0.10, 258.0, 0.045),
            math_card_idle: oklcha(0.0, 0.0, 0.0, 0.035),
            kbd_bg: oklcha(0.0, 0.0, 0.0, 0.055),
            kbd_bg_subtle: oklcha(0.0, 0.0, 0.0, 0.032),
            kbd_border: oklcha(0.0, 0.0, 0.0, 0.10),
            kbd_border_subtle: oklcha(0.0, 0.0, 0.0, 0.065),
            kbd_text: oklch(0.42, 0.010, 258.0),
            footer_bg: oklcha(0.0, 0.0, 0.0, 0.03),
            preview_bg: oklcha(0.0, 0.0, 0.0, 0.022),
            meter_track: oklcha(0.0, 0.0, 0.0, 0.075),
            meter_fill_strong: oklch(0.54, 0.18, 252.0),
            meter_fill_soft: oklcha(0.54, 0.15, 252.0, 0.56),
            clear_bg: oklcha(0.0, 0.0, 0.0, 0.065),
            clear_hover: oklcha(0.0, 0.0, 0.0, 0.12),
        }
    }
}

/// Stable accent hue for a fallback app monogram based on its name.
pub fn monogram_tint(name: &str, dark: bool) -> (Color, Color) {
    let mut hash = 2166136261u32;
    for b in name.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(16777619);
    }
    let hue = (hash % 360) as f32;
    if dark {
        (oklcha(0.58, 0.13, hue, 0.28), oklch(0.88, 0.08, hue))
    } else {
        (oklcha(0.72, 0.12, hue, 0.22), oklch(0.42, 0.14, hue))
    }
}
