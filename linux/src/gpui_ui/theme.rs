use gpui::{rgb, Rgba, WindowAppearance};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "跟随系统",
            ThemeMode::Light => "浅色模式",
            ThemeMode::Dark => "深色模式",
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn from_setting(value: &str) -> Self {
        match value {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn state_value(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn is_dark(self, appearance: WindowAppearance) -> bool {
        match self {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        }
    }
}

/// Palette mirrors `windows/src/Core/ThemeManager.cs`. Keeping the tokens in
/// sync is what makes the two consoles read as one product.
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Rgba,
    pub titlebar: Rgba,
    pub sidebar: Rgba,
    pub card: Rgba,
    pub card_hover: Rgba,
    pub muted_bg: Rgba,
    pub input: Rgba,
    pub border: Rgba,
    pub window_border: Rgba,
    pub text: Rgba,
    pub secondary: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_soft: Rgba,
    pub success: Rgba,
    pub success_soft: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn new(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        if mode.is_dark(appearance) {
            Self {
                dark: true,
                bg: rgb(0x121417),
                titlebar: rgb(0x15181c),
                sidebar: rgb(0x16191e),
                card: rgb(0x1a1e24),
                card_hover: rgb(0x232931),
                muted_bg: rgb(0x15181d),
                input: rgb(0x161a20),
                border: rgb(0x2a3038),
                window_border: rgb(0x363d47),
                text: rgb(0xf1f3f5),
                secondary: rgb(0x9ea5b0),
                muted: rgb(0x6c737f),
                accent: rgb(0xf97324),
                accent_hover: rgb(0xff8236),
                accent_soft: rgb(0x3b2618),
                success: rgb(0x3dd68c),
                success_soft: rgb(0x182d22),
                danger: rgb(0xf0716d),
            }
        } else {
            Self {
                dark: false,
                bg: rgb(0xf5f6f8),
                titlebar: rgb(0xfafbfc),
                sidebar: rgb(0xf8f9fa),
                card: rgb(0xffffff),
                card_hover: rgb(0xeceef2),
                muted_bg: rgb(0xf0f2f5),
                input: rgb(0xffffff),
                border: rgb(0xe3e6eb),
                window_border: rgb(0xd0d5dd),
                text: rgb(0x1a1d21),
                secondary: rgb(0x5b616b),
                muted: rgb(0x8c939e),
                accent: rgb(0xf97324),
                accent_hover: rgb(0xff8236),
                accent_soft: rgb(0xfff1e6),
                success: rgb(0x229a5e),
                success_soft: rgb(0xe7f6ee),
                danger: rgb(0xdc4440),
            }
        }
    }

    pub fn font(&self) -> &'static str {
        "Noto Sans"
    }

    pub fn mono(&self) -> &'static str {
        "JetBrains Mono"
    }

    pub fn overlay(&self) -> Rgba {
        gpui::rgba(0x99000000)
    }
}
