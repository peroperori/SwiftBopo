use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Win32 `COLORREF` format (`0x00BBGGRR`).
    pub const fn to_colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }

    /// Construct from Win32 `COLORREF` (`0x00BBGGRR`).
    pub const fn from_colorref(c: u32) -> Self {
        Self {
            r: (c & 0xFF) as u8,
            g: ((c >> 8) & 0xFF) as u8,
            b: ((c >> 16) & 0xFF) as u8,
        }
    }

    pub fn blend(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * t).round() as u8,
        }
    }

    /// Relative perceived luminance check.
    pub fn is_dark(self) -> bool {
        let lum = 0.299 * self.r as f32 + 0.587 * self.g as f32 + 0.114 * self.b as f32;
        lum < 128.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomColorScheme {
    pub bg: RgbColor,
    pub border: RgbColor,
    pub accent: RgbColor,
    pub text_primary: RgbColor,
    pub text_secondary: RgbColor,
    pub text_on_accent: RgbColor,
}

impl Default for CustomColorScheme {
    fn default() -> Self {
        Self::dark_default()
    }
}

impl CustomColorScheme {
    pub const fn dark_default() -> Self {
        Self {
            bg: RgbColor::new(0x1E, 0x1F, 0x24),
            border: RgbColor::new(0x3C, 0x40, 0x49),
            accent: RgbColor::new(0x4C, 0x8D, 0xF6),
            text_primary: RgbColor::new(0xF1, 0xF3, 0xF4),
            text_secondary: RgbColor::new(0x9A, 0xA0, 0xA6),
            text_on_accent: RgbColor::new(0xFF, 0xFF, 0xFF),
        }
    }

    pub const fn light_default() -> Self {
        Self {
            bg: RgbColor::new(0xFF, 0xFF, 0xFF),
            border: RgbColor::new(0xDA, 0xDC, 0xE0),
            accent: RgbColor::new(0x1A, 0x73, 0xE8),
            text_primary: RgbColor::new(0x20, 0x21, 0x24),
            text_secondary: RgbColor::new(0x5F, 0x63, 0x68),
            text_on_accent: RgbColor::new(0xFF, 0xFF, 0xFF),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresetTheme {
    ClassicBlue,
    Daylight,
    Graphite,
    Sakura,
    Forest,
    Amber,
}

impl PresetTheme {
    pub const ALL: &'static [PresetTheme] = &[
        PresetTheme::ClassicBlue,
        PresetTheme::Daylight,
        PresetTheme::Graphite,
        PresetTheme::Sakura,
        PresetTheme::Forest,
        PresetTheme::Amber,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClassicBlue => "經典深藍",
            Self::Daylight => "清爽白晝",
            Self::Graphite => "極夜石墨",
            Self::Sakura => "櫻花粉霧",
            Self::Forest => "森林薄荷",
            Self::Amber => "暖陽琥珀",
        }
    }

    pub const fn colors(self) -> CustomColorScheme {
        match self {
            Self::ClassicBlue => CustomColorScheme::dark_default(),
            Self::Daylight => CustomColorScheme::light_default(),
            Self::Graphite => CustomColorScheme {
                bg: RgbColor::new(0x16, 0x17, 0x1A),
                border: RgbColor::new(0x32, 0x35, 0x3D),
                accent: RgbColor::new(0x7C, 0x9C, 0xB8),
                text_primary: RgbColor::new(0xEC, 0xEE, 0xF2),
                text_secondary: RgbColor::new(0x8D, 0x93, 0x9E),
                text_on_accent: RgbColor::new(0x0E, 0x10, 0x14),
            },
            Self::Sakura => CustomColorScheme {
                bg: RgbColor::new(0xFF, 0xF7, 0xF9),
                border: RgbColor::new(0xF0, 0xD2, 0xDC),
                accent: RgbColor::new(0xD9, 0x5B, 0x8A),
                text_primary: RgbColor::new(0x3B, 0x24, 0x2E),
                text_secondary: RgbColor::new(0x8A, 0x64, 0x73),
                text_on_accent: RgbColor::new(0xFF, 0xFF, 0xFF),
            },
            Self::Forest => CustomColorScheme {
                bg: RgbColor::new(0x17, 0x22, 0x1E),
                border: RgbColor::new(0x2D, 0x45, 0x3C),
                accent: RgbColor::new(0x3B, 0xB2, 0x83),
                text_primary: RgbColor::new(0xE8, 0xF5, 0xEE),
                text_secondary: RgbColor::new(0x8F, 0xB3, 0xA3),
                text_on_accent: RgbColor::new(0x0B, 0x1A, 0x14),
            },
            Self::Amber => CustomColorScheme {
                bg: RgbColor::new(0x23, 0x1E, 0x1A),
                border: RgbColor::new(0x4A, 0x3E, 0x34),
                accent: RgbColor::new(0xE5, 0x95, 0x3E),
                text_primary: RgbColor::new(0xFA, 0xF3, 0xEB),
                text_secondary: RgbColor::new(0xB8, 0xA4, 0x92),
                text_on_accent: RgbColor::new(0x1C, 0x14, 0x0C),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
    Preset(PresetTheme),
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub theme_mode: ThemeMode,
    pub custom_colors: CustomColorScheme,
    /// Font size scale in percent (`85..=135`, default `100`).
    pub font_scale: u16,
    /// Candidate window opacity in percent (`70..=100`, default `98`).
    pub opacity: u8,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            custom_colors: CustomColorScheme::dark_default(),
            font_scale: 100,
            opacity: 98,
        }
    }
}

impl AppearanceConfig {
    pub fn clamped_font_scale(&self) -> f32 {
        (self.font_scale.clamp(85, 135) as f32) / 100.0
    }

    pub fn clamped_opacity_byte(&self) -> u8 {
        let pct = self.opacity.clamp(70, 100) as f32;
        ((pct / 100.0) * 255.0).round().clamp(178.0, 255.0) as u8
    }

    pub fn resolved_colors(&self, system_dark: bool) -> CustomColorScheme {
        match self.theme_mode {
            ThemeMode::System => {
                if system_dark {
                    CustomColorScheme::dark_default()
                } else {
                    CustomColorScheme::light_default()
                }
            }
            ThemeMode::Dark => CustomColorScheme::dark_default(),
            ThemeMode::Light => CustomColorScheme::light_default(),
            ThemeMode::Preset(preset) => preset.colors(),
            ThemeMode::Custom => self.custom_colors.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_colorref_roundtrip() {
        let c = RgbColor::from_hex("#4C8DF6").unwrap();
        assert_eq!(c, RgbColor::new(0x4C, 0x8D, 0xF6));
        assert_eq!(c.to_hex(), "#4C8DF6");
        assert_eq!(RgbColor::from_hex("1a73e8").unwrap(), RgbColor::new(0x1A, 0x73, 0xE8));
        assert!(RgbColor::from_hex("#12345").is_none());
        assert_eq!(RgbColor::from_colorref(c.to_colorref()), c);
    }

    #[test]
    fn resolves_presets_and_system_theme() {
        let mut cfg = AppearanceConfig::default();
        assert_eq!(cfg.resolved_colors(true), CustomColorScheme::dark_default());
        assert_eq!(cfg.resolved_colors(false), CustomColorScheme::light_default());

        cfg.theme_mode = ThemeMode::Preset(PresetTheme::Sakura);
        assert_eq!(cfg.resolved_colors(true), PresetTheme::Sakura.colors());

        cfg.theme_mode = ThemeMode::Custom;
        cfg.custom_colors.accent = RgbColor::new(0xFF, 0x00, 0x88);
        assert_eq!(cfg.resolved_colors(false).accent, RgbColor::new(0xFF, 0x00, 0x88));
    }
}
