//! The Stitch design tokens used by every Utahime screen.
//!
//! The reference design is obsidian-first: neutral charcoal surfaces, crisp white type, a
//! 6px radius, and a cover-derived accent that tints only highlights and progress. Surfaces
//! stay neutral so large covers never wash the whole interface into an unreadable color.

use cpui::{Color, Theme};
use utahime_theme::{Palette, Rgb};

/// Spacing scale from the reference design, in logical pixels.
pub mod gap {
    /// Tight spacing between an icon and its label.
    pub const XS: f32 = 4.0;
    /// Spacing between adjacent controls.
    pub const SM: f32 = 8.0;
    /// Spacing inside a group.
    pub const MD: f32 = 12.0;
    /// Default gutter.
    pub const LG: f32 = 16.0;
    /// Generous gutter around a hero section.
    pub const XL: f32 = 24.0;
    /// Gap between major page sections.
    pub const SECTION: f32 = 28.0;
}

/// Corner radii from the reference design, in logical pixels.
pub mod radius {
    /// Small badges and cover thumbnails.
    pub const SM: f32 = 4.0;
    /// Cards, panels, and inputs.
    pub const MD: f32 = 6.0;
    /// Large panels.
    pub const LG: f32 = 8.0;
}

/// Fixed neutral surfaces, independent of the current cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surface {
    /// The window frame behind all panels.
    pub background: Rgb,
    /// The main panel.
    pub surface: Rgb,
    /// A card inside the panel.
    pub card: Rgb,
    /// A hovered or selected row.
    pub elevated: Rgb,
    /// The strongest neutral fill, used for sliders and pressed chips.
    pub highest: Rgb,
    /// Body text.
    pub foreground: Rgb,
    /// Secondary metadata.
    pub muted: Rgb,
    /// Quiet borders.
    pub outline: Rgb,
    /// Visible borders and dividers.
    pub outline_variant: Rgb,
}

/// Surface tokens for the dark (default) appearance.
pub const DARK: Surface = Surface {
    background: Rgb::new(0x09, 0x09, 0x0B),
    surface: Rgb::new(0x12, 0x12, 0x15),
    card: Rgb::new(0x18, 0x18, 0x1D),
    elevated: Rgb::new(0x22, 0x22, 0x29),
    highest: Rgb::new(0x2C, 0x2C, 0x35),
    foreground: Rgb::new(0xFA, 0xFA, 0xFA),
    muted: Rgb::new(0xA1, 0xA1, 0xAA),
    outline: Rgb::new(0x71, 0x71, 0x7A),
    outline_variant: Rgb::new(0x27, 0x27, 0x2F),
};

/// Surface tokens for the light appearance.
pub const LIGHT: Surface = Surface {
    background: Rgb::new(0xF4, 0xF4, 0xF5),
    surface: Rgb::new(0xFF, 0xFF, 0xFF),
    card: Rgb::new(0xFA, 0xFA, 0xFA),
    elevated: Rgb::new(0xF4, 0xF4, 0xF5),
    highest: Rgb::new(0xE4, 0xE4, 0xE7),
    foreground: Rgb::new(0x09, 0x09, 0x0B),
    muted: Rgb::new(0x52, 0x52, 0x5B),
    outline: Rgb::new(0x71, 0x71, 0x7A),
    outline_variant: Rgb::new(0xE4, 0xE4, 0xE7),
};

/// Selects the neutral surfaces for an appearance.
#[must_use]
pub const fn surfaces(dark: bool) -> Surface {
    if dark { DARK } else { LIGHT }
}

/// Tones down a cover-derived accent so bright covers do not glare.
///
/// Hue is preserved; lightness and saturation are pulled towards a readable middle, then the
/// accent is mixed towards black (dark UI) or white (light UI) until it is still distinct from
/// the background. Body text never uses this color.
#[must_use]
pub fn tone_accent(color: Rgb, dark: bool) -> Rgb {
    let max_lightness = if dark { 0.66 } else { 0.48 };
    let min_lightness = if dark { 0.34 } else { 0.30 };
    let mut accent = color;
    if accent.lightness() > max_lightness {
        accent = accent.with_lightness(max_lightness);
    }
    if accent.lightness() < min_lightness {
        accent = accent.with_lightness(min_lightness);
    }
    if accent.saturation() > 0.72 {
        accent = accent.with_saturation(0.72);
    }
    // A small step towards a neutral gray takes the glare off fluorescent covers.
    accent = accent.mix(Rgb::new(0x71, 0x71, 0x7A), 0.12);
    let surface = surfaces(dark).card;
    let extreme = if surface.luminance() < 0.18 {
        Rgb::WHITE
    } else {
        Rgb::BLACK
    };
    for step in 1..=60 {
        let candidate = accent.mix(extreme, step as f32 / 100.0);
        if candidate.contrast(surface) >= 2.5 {
            return candidate;
        }
    }
    extreme.mix(surface, 0.25)
}

/// Fine-tunes the accent used for the now-playing hero, where a brighter highlight is welcome.
#[must_use]
pub fn highlight_accent(accent: Rgb, dark: bool) -> Rgb {
    let target = if dark { 0.78 } else { 0.42 };
    let tinted = accent.with_lightness(target);
    let base = surfaces(dark);
    if tinted.contrast(base.card) >= 2.0 || dark {
        tinted
    } else {
        utahime_theme::ensure_contrast(tinted, base.card, 2.0)
    }
}

/// Builds the CPUI theme from fixed neutral surfaces and a toned cover accent.
#[must_use]
pub fn stitch_theme(palette: &Palette, dark: bool) -> Theme {
    let color = |rgb: Rgb| Color::hex(rgb.to_hex());
    let s = surfaces(dark);
    let base = if dark { Theme::dark() } else { Theme::light() };
    let accent = color(tone_accent(palette.accent, dark));
    let foreground = color(s.foreground);
    Theme {
        background: color(s.background),
        foreground,
        surface: color(s.card),
        muted: color(s.surface),
        muted_foreground: color(s.muted),
        border: color(s.outline_variant),
        border_strong: color(s.outline),
        accent,
        accent_hover: accent.mix(foreground, if dark { 0.12 } else { 0.08 }),
        accent_active: accent.mix(foreground, if dark { 0.2 } else { 0.14 }),
        accent_foreground: if dark {
            color(Rgb::BLACK)
        } else {
            color(Rgb::WHITE)
        },
        secondary: color(s.elevated),
        secondary_foreground: foreground,
        ring: accent.alpha(0.3),
        selection: accent.alpha(0.2),
        radius: radius::MD,
        radius_sm: radius::SM,
        radius_lg: radius::LG,
        spacing: gap::SM,
        motion: 0.1,
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_covers_are_toned_down_but_stay_visible() {
        let bright = Rgb::new(0xFF, 0xFA, 0x00);
        let toned = tone_accent(bright, true);
        assert!(toned.lightness() < bright.lightness());
        assert!(toned.saturation() <= 0.73);
        assert!(toned.contrast(DARK.card) >= 2.5);
    }

    #[test]
    fn dark_covers_are_lifted_enough_to_show_against_the_surface() {
        let dark = Rgb::new(0x08, 0x0A, 0x1A);
        let toned = tone_accent(dark, true);
        assert!(toned.lightness() > dark.lightness());
        assert!(toned.contrast(DARK.card) >= 2.5);
    }

    #[test]
    fn body_text_keeps_readable_contrast_in_both_appearances() {
        for dark in [true, false] {
            let surface = surfaces(dark);
            assert!(surface.foreground.contrast(surface.card) >= 4.5);
            assert!(surface.muted.contrast(surface.card) >= 4.5);
            let theme = stitch_theme(&Palette::fallback(), dark);
            assert_eq!(theme.radius, radius::MD);
        }
    }
}
