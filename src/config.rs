use crate::i18n::{Lang, pick};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_CLIENT_ID: &str = "YOUR_DISCORD_CLIENT_ID";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PriorityMode {
    MusicFirst,
    AppsFirst,
    AppsOnly,
    MusicOnly,
}

impl PriorityMode {
    pub fn next(self) -> Self {
        match self {
            Self::MusicFirst => Self::AppsFirst,
            Self::AppsFirst => Self::AppsOnly,
            Self::AppsOnly => Self::MusicOnly,
            Self::MusicOnly => Self::MusicFirst,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::MusicFirst => pick(lang, "Музыка → Программы", "Music → Apps"),
            Self::AppsFirst => pick(lang, "Программы → Музыка", "Apps → Music"),
            Self::AppsOnly => pick(lang, "Только программы", "Apps only"),
            Self::MusicOnly => pick(lang, "Только музыка", "Music only"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusDisplayMode {
    Details,
    State,
    AppName,
}

impl StatusDisplayMode {
    pub fn next(self) -> Self {
        match self {
            Self::Details => Self::State,
            Self::State => Self::AppName,
            Self::AppName => Self::Details,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Details => pick(lang, "Трек / Программа", "Track / App"),
            Self::State => pick(lang, "Исполнитель / ОЗУ", "Artist / RAM"),
            Self::AppName => pick(lang, "Имя приложения", "App name"),
        }
    }

    pub fn as_ipc_int(self) -> u8 {
        match self {
            Self::AppName => 0,
            Self::State => 1,
            Self::Details => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsProviderPreset {
    BetterLyricsFirst,
    MusixmatchFirst,
    LrclibFirst,
    BetterLyricsOnly,
    MusixmatchOnly,
    LrclibOnly,
}

impl LyricsProviderPreset {
    pub fn next(self) -> Self {
        match self {
            Self::BetterLyricsFirst => Self::MusixmatchFirst,
            Self::MusixmatchFirst => Self::LrclibFirst,
            Self::LrclibFirst => Self::BetterLyricsOnly,
            Self::BetterLyricsOnly => Self::MusixmatchOnly,
            Self::MusixmatchOnly => Self::LrclibOnly,
            Self::LrclibOnly => Self::BetterLyricsFirst,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::BetterLyricsFirst => "Better Lyrics → LRCLIB → MXM",
            Self::MusixmatchFirst => "Musixmatch → Better Lyrics → LRCLIB",
            Self::LrclibFirst => "LRCLIB → Better Lyrics → MXM",
            Self::BetterLyricsOnly => {
                pick(lang, "Только Better Lyrics (TTML)", "Better Lyrics only (TTML)")
            }
            Self::MusixmatchOnly => pick(lang, "Только Musixmatch", "Musixmatch only"),
            Self::LrclibOnly => pick(lang, "Только LRCLIB", "LRCLIB only"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsAlign {
    Center,
    Left,
}

impl LyricsAlign {
    pub fn toggle(self) -> Self {
        match self {
            Self::Center => Self::Left,
            Self::Left => Self::Center,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Center => pick(lang, "По центру", "Center"),
            Self::Left => pick(lang, "По левому краю", "Left"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsDimLevel {
    Soft,
    Medium,
    Strong,
}

impl LyricsDimLevel {
    pub fn next(self) -> Self {
        match self {
            Self::Soft => Self::Medium,
            Self::Medium => Self::Strong,
            Self::Strong => Self::Soft,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Soft => pick(lang, "Слабое", "Soft"),
            Self::Medium => pick(lang, "Среднее", "Medium"),
            Self::Strong => pick(lang, "Сильное", "Strong"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: Lang,
    pub client_id: String,
    pub priority_mode: PriorityMode,
    pub status_display_mode: StatusDisplayMode,
    pub auto_discord_catalog: bool,
    pub detect_all_apps: bool,
    pub show_cover: bool,
    pub show_timestamps: bool,
    pub fallback_to_other_sessions: bool,
    #[serde(alias = "show_ae_ram")]
    pub show_creative_ram: bool,
    pub start_minimized: bool,
    pub ignored_apps: Vec<String>,
    /// Персональные Client ID под конкретные .exe (например "fl64.exe" = "123...")
    pub app_client_ids: HashMap<String, String>,

    // Настройки текста песен
    pub lyrics_preset: LyricsProviderPreset,
    pub betterlyrics_api_key: String,
    pub lyrics_font_size: i32,
    pub lyrics_align: LyricsAlign,
    pub lyrics_word_sync: bool,
    pub lyrics_frameless: bool,
    pub lyrics_topmost: bool,
    pub lyrics_dim: LyricsDimLevel,
    pub lyrics_offset_ms: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Lang::default(),
            client_id: DEFAULT_CLIENT_ID.to_string(),
            priority_mode: PriorityMode::MusicFirst,
            status_display_mode: StatusDisplayMode::Details,
            auto_discord_catalog: true,
            detect_all_apps: true,
            show_cover: true,
            show_timestamps: true,
            fallback_to_other_sessions: true,
            show_creative_ram: true,
            start_minimized: false,
            ignored_apps: vec!["chrome.exe".to_string()],
            app_client_ids: HashMap::new(),

            lyrics_preset: LyricsProviderPreset::BetterLyricsFirst,
            betterlyrics_api_key: String::new(),
            lyrics_font_size: 28,
            lyrics_align: LyricsAlign::Center,
            lyrics_word_sync: true,
            lyrics_frameless: false,
            lyrics_topmost: false,
            lyrics_dim: LyricsDimLevel::Medium,
            lyrics_offset_ms: 0,
        }
    }
}

impl Config {
    pub fn path_next_to_exe() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("config.toml")))
            .unwrap_or_else(|| PathBuf::from("config.toml"))
    }

    pub fn load_or_create(path: &Path) -> Self {
        if !path.exists() {
            let cfg = Self::default();
            let _ = cfg.save(path);
            return cfg;
        }

        fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str::<Config>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut copy = self.clone();
        copy.client_id = copy.client_id.trim().to_string();
        copy.betterlyrics_api_key = copy.betterlyrics_api_key.trim().to_string();
        if let Ok(serialized) = toml::to_string_pretty(&copy) {
            fs::write(path, serialized)
        } else {
            Ok(())
        }
    }

    pub fn is_valid_client_id(&self) -> bool {
        let id = self.client_id.trim();
        !id.is_empty() && id != DEFAULT_CLIENT_ID
    }

    pub fn custom_id_for_exe(&self, exe_name: &str) -> Option<&str> {
        let lower = exe_name.trim().to_lowercase();
        self.app_client_ids
            .iter()
            .find(|(k, _)| k.trim().to_lowercase() == lower)
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty() && *v != DEFAULT_CLIENT_ID)
    }

    pub fn is_app_ignored(ignored_apps: &[String], source_app_id: &str) -> bool {
        let app_lower = source_app_id.to_lowercase();
        ignored_apps.iter().any(|pattern| {
            let p = pattern.trim().to_lowercase();
            !p.is_empty() && app_lower.contains(&p)
        })
    }
}