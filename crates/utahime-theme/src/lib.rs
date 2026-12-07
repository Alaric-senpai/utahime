//! Cover-derived palettes and readable theme colors.
//!
//! The crate downscales a cover by sampling, quantizes its colors, and picks a dominant color and
//! an accent. [`theme_colors`] turns a palette into day or night roles and adjusts lightness
//! until body text reaches WCAG AA contrast. Nothing here depends on CPUI, so the math is tested
//! without a window.

/// An opaque color with 8-bit components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// White.
    pub const WHITE: Rgb = Rgb::new(255, 255, 255);
    /// Black.
    pub const BLACK: Rgb = Rgb::new(0, 0, 0);

    /// Builds a color from its components.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Builds a color from `0xRRGGBB`.
    #[must_use]
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xff) as u8,
            g: ((hex >> 8) & 0xff) as u8,
            b: (hex & 0xff) as u8,
        }
    }

    /// Packs the color as `0xRRGGBB`.
    #[must_use]
    pub const fn to_hex(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }

    /// The channels as fractions from 0 to 1.
    fn fractions(self) -> (f32, f32, f32) {
        (
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
        )
    }

    /// Relative luminance for WCAG contrast.
    #[must_use]
    pub fn luminance(self) -> f32 {
        let (r, g, b) = self.fractions();
        let linear = |channel: f32| {
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    /// WCAG contrast ratio against `other`, from 1 to 21.
    #[must_use]
    pub fn contrast(self, other: Rgb) -> f32 {
        let (lighter, darker) = {
            let (a, b) = (self.luminance(), other.luminance());
            if a >= b { (a, b) } else { (b, a) }
        };
        (lighter + 0.05) / (darker + 0.05)
    }

    /// Mixes towards `other`; `t` is clamped to 0–1.
    #[must_use]
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let blend = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Rgb::new(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
        )
    }

    /// HSL lightness, from 0 (black) to 1 (white).
    #[must_use]
    pub fn lightness(self) -> f32 {
        let (r, g, b) = self.fractions();
        (r.max(g).max(b) + r.min(g).min(b)) / 2.0
    }

    /// HSL saturation, from 0 (gray) to 1.
    #[must_use]
    pub fn saturation(self) -> f32 {
        let (r, g, b) = self.fractions();
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let lightness = (max + min) / 2.0;
        if max <= min {
            0.0
        } else {
            (max - min) / (1.0 - (2.0 * lightness - 1.0).abs())
        }
    }

    /// Rebuilds the color with a new HSL lightness, keeping hue and saturation.
    #[must_use]
    pub fn with_lightness(self, lightness: f32) -> Rgb {
        let (hue, saturation, _) = self.to_hsl();
        from_hsl(hue, saturation, lightness.clamp(0.0, 1.0))
    }

    /// Rebuilds the color with a new HSL saturation, keeping hue and lightness.
    #[must_use]
    pub fn with_saturation(self, saturation: f32) -> Rgb {
        let (hue, _, lightness) = self.to_hsl();
        from_hsl(hue, saturation.clamp(0.0, 1.0), lightness)
    }

    /// Splits into hue (0–1), saturation, and lightness.
    fn to_hsl(self) -> (f32, f32, f32) {
        let (r, g, b) = self.fractions();
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let lightness = (max + min) / 2.0;
        if max <= min {
            return (0.0, 0.0, lightness);
        }
        let delta = max - min;
        let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
        let hue = if max == r {
            ((g - b) / delta).rem_euclid(6.0)
        } else if max == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        } / 6.0;
        (hue, saturation, lightness)
    }
}

fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> Rgb {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue * 6.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let m = lightness - chroma / 2.0;
    let channel = |value: f32| ((value + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb::new(channel(r), channel(g), channel(b))
}

/// The two colors chosen from a cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The most representative color.
    pub dominant: Rgb,
    /// A contrasting color for controls and highlights.
    pub accent: Rgb,
}

impl Palette {
    /// A neutral indigo palette used when a track has no cover.
    #[must_use]
    pub const fn fallback() -> Self {
        Self {
            dominant: Rgb::new(0x3f, 0x3f, 0x46),
            accent: Rgb::new(0x63, 0x66, 0xf1),
        }
    }

    /// Rebuilds a palette from cached hex values.
    #[must_use]
    pub const fn from_hex(dominant: u32, accent: u32) -> Self {
        Self {
            dominant: Rgb::from_hex(dominant),
            accent: Rgb::from_hex(accent),
        }
    }

    /// Extracts a palette from straight RGBA pixels.
    ///
    /// Pixels are sampled so large covers cost the same as small ones, transparent pixels are
    /// ignored, and colors are quantized to 5 bits per channel before counting. Saturated pixels
    /// weigh more so a colorful subject wins over a large flat border.
    ///
    /// Returns `None` when the image has no visible pixels.
    #[must_use]
    pub fn from_rgba(rgba: &[u8], width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let expected = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        if rgba.len() < expected {
            return None;
        }
        let longest = width.max(height);
        let step = (longest / 64).max(1);

        // Bucket key is 15 bits; each entry keeps the weighted count and weighted color sums.
        let mut buckets: std::collections::HashMap<u16, Bucket> = std::collections::HashMap::new();
        let mut y = 0;
        while y < height {
            let mut x = 0;
            while x < width {
                let offset = (usize::try_from(y).ok()? * usize::try_from(width).ok()?
                    + usize::try_from(x).ok()?)
                    * 4;
                let alpha = rgba[offset + 3];
                if alpha >= 128 {
                    let (r, g, b) = (rgba[offset], rgba[offset + 1], rgba[offset + 2]);
                    let key = u16::from(r >> 3) << 10 | u16::from(g >> 3) << 5 | u16::from(b >> 3);
                    let weight = 1.0 + Rgb::new(r, g, b).saturation() * 2.0;
                    let bucket = buckets.entry(key).or_default();
                    bucket.weight += weight;
                    bucket.red += f32::from(r) * weight;
                    bucket.green += f32::from(g) * weight;
                    bucket.blue += f32::from(b) * weight;
                }
                x += step;
            }
            y += step;
        }

        let mut dominant = None;
        let mut dominant_weight = 0.0_f32;
        for bucket in buckets.values() {
            if bucket.weight > dominant_weight {
                dominant_weight = bucket.weight;
                dominant = Some(bucket.color());
            }
        }
        let dominant = dominant?;

        // Accent: the most prominent color that differs clearly from the dominant one.
        let mut accent = None;
        let mut accent_score = 0.0_f32;
        for bucket in buckets.values() {
            let color = bucket.color();
            if color_distance(color, dominant) < 0.22 {
                continue;
            }
            let score = bucket.weight * (0.15 + color.saturation());
            if score > accent_score {
                accent_score = score;
                accent = Some(color);
            }
        }
        let accent = accent.unwrap_or_else(|| {
            dominant
                .with_saturation((dominant.saturation() * 1.5).min(0.8))
                .with_lightness(if dominant.luminance() < 0.4 {
                    0.62
                } else {
                    0.42
                })
        });

        Some(Palette { dominant, accent })
    }
}

#[derive(Default)]
struct Bucket {
    weight: f32,
    red: f32,
    green: f32,
    blue: f32,
}

impl Bucket {
    fn color(&self) -> Rgb {
        let channel = |sum: f32| (sum / self.weight).round().clamp(0.0, 255.0) as u8;
        Rgb::new(channel(self.red), channel(self.green), channel(self.blue))
    }
}

fn color_distance(left: Rgb, right: Rgb) -> f32 {
    let (lr, lg, lb) = left.fractions();
    let (rr, rg, rb) = right.fractions();
    ((lr - rr).powi(2) + (lg - rg).powi(2) + (lb - rb).powi(2)).sqrt()
}

/// The roles the interface needs from one palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeColors {
    /// Window background.
    pub background: Rgb,
    /// Raised surfaces and cards.
    pub surface: Rgb,
    /// Body text.
    pub foreground: Rgb,
    /// Subtle fills and panels.
    pub muted: Rgb,
    /// Secondary text.
    pub muted_foreground: Rgb,
    /// Dividers and borders.
    pub border: Rgb,
    /// Controls and highlights.
    pub accent: Rgb,
    /// Text on the accent.
    pub accent_foreground: Rgb,
}

/// Builds day (`dark = false`) or night (`dark = true`) roles from `palette`.
///
/// The palette tints the neutrals at low saturation. Body and secondary text are adjusted until
/// they reach 4.5:1 against the background; the accent reaches at least 3:1 as a control color,
/// and the text on it reaches 4.5:1.
#[must_use]
pub fn theme_colors(palette: &Palette, dark: bool) -> ThemeColors {
    let base = palette.dominant;
    let neutral = |lightness: f32, max_saturation: f32| {
        base.with_saturation(base.saturation().min(max_saturation))
            .with_lightness(lightness)
    };
    let (background, surface, foreground, muted, border_lightness) = if dark {
        (
            neutral(0.10, 0.22),
            neutral(0.14, 0.20),
            neutral(0.94, 0.08),
            neutral(0.18, 0.18),
            0.30,
        )
    } else {
        (
            neutral(0.97, 0.10),
            neutral(0.99, 0.08),
            neutral(0.13, 0.08),
            neutral(0.93, 0.10),
            0.82,
        )
    };
    let foreground = ensure_contrast(foreground, background, 4.5);
    let muted_foreground = ensure_contrast(foreground.mix(background, 0.45), background, 4.5);
    let border = neutral(border_lightness, 0.15);
    let accent = ensure_contrast(palette.accent, background, 3.0);
    let accent_foreground = ensure_contrast(
        if accent.contrast(Rgb::WHITE) >= accent.contrast(Rgb::BLACK) {
            Rgb::WHITE
        } else {
            Rgb::BLACK
        },
        accent,
        4.5,
    );
    ThemeColors {
        background,
        surface,
        foreground,
        muted,
        muted_foreground,
        border,
        accent,
        accent_foreground,
    }
}

/// The fallback theme used when a track has no cover.
#[must_use]
pub fn fallback_theme(dark: bool) -> ThemeColors {
    theme_colors(&Palette::fallback(), dark)
}

/// Moves `foreground` towards white or black until it reaches `target` contrast on `background`.
///
/// The result keeps the original hue for as long as possible; only lightness changes.
#[must_use]
pub fn ensure_contrast(foreground: Rgb, background: Rgb, target: f32) -> Rgb {
    if foreground.contrast(background) >= target {
        return foreground;
    }
    let extreme = if Rgb::WHITE.contrast(background) >= Rgb::BLACK.contrast(background) {
        Rgb::WHITE
    } else {
        Rgb::BLACK
    };
    for step in 1..=100 {
        let candidate = foreground.mix(extreme, step as f32 / 100.0);
        if candidate.contrast(background) >= target {
            return candidate;
        }
    }
    extreme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_on_white_is_twenty_one_to_one() {
        let ratio = Rgb::BLACK.contrast(Rgb::WHITE);
        assert!((ratio - 21.0).abs() < 0.01, "got {ratio}");
        assert!((Rgb::WHITE.contrast(Rgb::BLACK) - ratio).abs() < 0.001);
    }

    #[test]
    fn hsl_round_trips_common_colors() {
        for color in [
            Rgb::new(0x63, 0x66, 0xf1),
            Rgb::new(0xd9, 0x28, 0x28),
            Rgb::new(0x16, 0xa3, 0x4a),
            Rgb::new(0x80, 0x80, 0x80),
            Rgb::WHITE,
            Rgb::BLACK,
        ] {
            let rebuilt = color.with_lightness(color.lightness());
            assert!(
                color_distance(color, rebuilt) < 0.02,
                "{color:?} rebuilt as {rebuilt:?}"
            );
        }
    }

    #[test]
    fn ensure_contrast_reaches_the_target_on_any_background() {
        for background in [
            Rgb::WHITE,
            Rgb::BLACK,
            Rgb::new(0x80, 0x80, 0x80),
            Rgb::new(0x3f, 0x3f, 0x46),
            Rgb::new(0xff, 0xf0, 0x00),
        ] {
            for foreground in [
                Rgb::new(0x80, 0x80, 0x80),
                Rgb::new(0x3f, 0x3f, 0x46),
                Rgb::WHITE,
                Rgb::BLACK,
            ] {
                let adjusted = ensure_contrast(foreground, background, 4.5);
                assert!(
                    adjusted.contrast(background) >= 4.5,
                    "{adjusted:?} on {background:?} is {}",
                    adjusted.contrast(background)
                );
            }
        }
    }

    #[test]
    fn every_role_meets_its_contrast_target() {
        for palette in [
            Palette::fallback(),
            Palette::from_hex(0xff_ff_ff, 0xff_ff_ff),
            Palette::from_hex(0x00_00_00, 0x00_00_00),
            Palette::from_hex(0xd9_28_28, 0xf5_9e_0b),
            Palette::from_hex(0x1e_40_af, 0x16_a3_4a),
            Palette::from_hex(0x80_80_80, 0x80_80_80),
        ] {
            for dark in [false, true] {
                let colors = theme_colors(&palette, dark);
                assert!(
                    colors.foreground.contrast(colors.background) >= 4.5,
                    "body text on {palette:?} dark={dark}"
                );
                assert!(
                    colors.muted_foreground.contrast(colors.background) >= 4.5,
                    "secondary text on {palette:?} dark={dark}"
                );
                assert!(
                    colors.accent.contrast(colors.background) >= 3.0,
                    "accent on {palette:?} dark={dark}"
                );
                assert!(
                    colors.accent_foreground.contrast(colors.accent) >= 4.5,
                    "text on accent for {palette:?} dark={dark}"
                );
            }
        }
    }

    #[test]
    fn night_backgrounds_are_dark_and_day_backgrounds_are_light() {
        let palette = Palette::from_hex(0x1e_40_af, 0xf5_9e_0b);
        assert!(theme_colors(&palette, true).background.luminance() < 0.1);
        assert!(theme_colors(&palette, false).background.luminance() > 0.85);
    }

    #[test]
    fn extraction_finds_a_dominant_color() {
        let mut rgba = Vec::new();
        for _ in 0..16 {
            rgba.extend_from_slice(&[20, 40, 200, 255]);
        }
        for _ in 0..4 {
            rgba.extend_from_slice(&[220, 30, 30, 255]);
        }
        let palette = Palette::from_rgba(&rgba, 5, 4).expect("palette");
        assert!(
            palette.dominant.b > palette.dominant.r,
            "blue should dominate: {:?}",
            palette.dominant
        );
    }

    #[test]
    fn extraction_skips_transparent_pixels_and_rejects_empty_images() {
        let rgba = [255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 200, 10, 255];
        let palette = Palette::from_rgba(&rgba, 2, 2).expect("one visible pixel");
        assert_eq!(palette.dominant, Rgb::new(10, 200, 10));
        assert!(Palette::from_rgba(&[0, 0, 0, 0], 1, 1).is_none());
        assert!(Palette::from_rgba(&[], 0, 0).is_none());
        assert!(Palette::from_rgba(&[1, 2, 3, 255], 2, 2).is_none());
    }

    #[test]
    fn accent_differs_from_a_flat_cover() {
        let rgba = [
            90, 90, 90, 255, 90, 90, 90, 255, 90, 90, 90, 255, 90, 90, 90, 255,
        ];
        let palette = Palette::from_rgba(&rgba, 2, 2).expect("palette");
        assert_eq!(palette.dominant, Rgb::new(90, 90, 90));
        assert_ne!(palette.accent, palette.dominant);
    }

    #[test]
    fn cached_hex_round_trips() {
        let palette = Palette::from_hex(0x12_34_56, 0xab_cd_ef);
        assert_eq!(palette.dominant, Rgb::new(0x12, 0x34, 0x56));
        assert_eq!(palette.accent, Rgb::new(0xab, 0xcd, 0xef));
        assert_eq!(palette.dominant.to_hex(), 0x12_34_56);
    }
}
