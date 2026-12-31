use serde::Deserialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

const DETECTABLE_URL: &str = "https://discord.com/api/v10/applications/detectable";
const CATALOG_TTL_SECS: u64 = 7 * 24 * 3600;
const MAX_HOT_CACHE: usize = 64;

#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub icon_url: Option<String>,
}

#[derive(Deserialize)]
struct RawApp {
    id: String,
    name: String,
    icon: Option<String>,
    #[serde(default)]
    executables: Vec<RawExe>,
}

#[derive(Deserialize)]
struct RawExe {
    name: String,
    os: Option<String>,
    #[serde(default)]
    is_launcher: bool,
}

#[derive(Debug, Default)]
pub struct DiscordCatalog {
    hot_cache: HashMap<String, Option<CatalogEntry>>,
}

impl DiscordCatalog {
    pub fn check_needs_refresh() -> (Self, bool) {
        // Удаляем старый тяжёлый TOML-кэш от прошлой версии, если остался
        let old_toml = cache_dir_file("discord_catalog.toml");
        if old_toml.exists() {
            let _ = fs::remove_file(old_toml);
        }

        let path = cache_path();
        let Ok(file) = File::open(&path) else {
            return (Self::default(), true);
        };
        let mut reader = BufReader::new(file);
        let mut first_line = String::new();
        if reader.read_line(&mut first_line).is_err() {
            return (Self::default(), true);
        }

        let expired = first_line
            .trim()
            .strip_prefix("#updated_at=")
            .and_then(|s| s.parse::<u64>().ok())
            .map(|ts| now_secs().saturating_sub(ts) > CATALOG_TTL_SECS)
            .unwrap_or(true);

        (Self::default(), expired)
    }

    pub fn clear_hot_cache(&mut self) {
        self.hot_cache.clear();
    }

    pub fn fetch_and_save() -> bool {
        let config = Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .timeout_global(Some(Duration::from_secs(20)))
            .build();
        let agent: Agent = config.into();

        let Ok(mut resp) = agent
            .get(DETECTABLE_URL)
            .header("User-Agent", "SmtcDiscordRpc/0.1.0")
            .call()
        else {
            return false;
        };

        let reader = BufReader::new(resp.body_mut().as_reader());
        let Ok(raw_list) = serde_json::from_reader::<_, Vec<RawApp>>(reader) else {
            return false;
        };

        let Ok(out_file) = File::create(cache_path()) else {
            return false;
        };
        let mut writer = BufWriter::new(out_file);
        let _ = writeln!(writer, "#updated_at={}", now_secs());

        for app in raw_list {
            let icon_hash = app.icon.as_deref().map(str::trim).unwrap_or("");
            let clean_name = sanitize_tsv(&app.name);
            let clean_id = sanitize_tsv(&app.id);

            for exe in app.executables {
                if let Some(os) = exe.os.as_deref()
                    && os != "win32"
                {
                    continue;
                }
                let filename = exe
                    .name
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&exe.name)
                    .trim()
                    .to_lowercase();
                if !filename.ends_with(".exe") || filename.contains('\t') {
                    continue;
                }
                let launcher_flag = if exe.is_launcher { '1' } else { '0' };
                let _ = writeln!(
                    writer,
                    "{filename}\t{clean_id}\t{clean_name}\t{icon_hash}\t{launcher_flag}"
                );
            }
        }

        let _ = writer.flush();
        true
    }

    pub fn find_by_exe(&mut self, exe_name: &str) -> Option<CatalogEntry> {
        let key = exe_name.trim().to_lowercase();
        if key.is_empty() {
            return None;
        }
        if let Some(cached) = self.hot_cache.get(&key) {
            return cached.clone();
        }

        let found = scan_tsv_for_exe(&key);
        if self.hot_cache.len() >= MAX_HOT_CACHE {
            self.hot_cache.clear();
        }
        self.hot_cache.insert(key, found.clone());
        found
    }

    pub fn find_for_smtc(&mut self, app_id: &str) -> Option<CatalogEntry> {
        let lower = app_id.trim().to_lowercase();
        if lower.ends_with(".exe") {
            return self.find_by_exe(&lower);
        }
        if lower.contains("spotifymusic") || lower.contains("spotify") {
            return self.find_by_exe("spotify.exe");
        }
        if lower.contains("applemusic") {
            return self
                .find_by_exe("applemusic.exe")
                .or_else(|| self.find_by_exe("itunes.exe"));
        }
        if lower.contains("chrome") {
            return self.find_by_exe("chrome.exe");
        }
        if lower.contains("msedge") {
            return self.find_by_exe("msedge.exe");
        }
        if lower.contains("firefox") {
            return self.find_by_exe("firefox.exe");
        }
        if lower.contains("yandex") {
            return self.find_by_exe("browser.exe");
        }
        None
    }
}

fn scan_tsv_for_exe(key: &str) -> Option<CatalogEntry> {
    let file = File::open(cache_path()).ok()?;
    let mut reader = BufReader::with_capacity(8192, file);
    let mut line = String::with_capacity(128);
    let mut best: Option<CatalogEntry> = None;

    loop {
        line.clear();
        let n = reader.read_line(&mut line).ok()?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }

        let mut parts = trimmed.splitn(5, '\t');
        if parts.next() != Some(key) {
            continue;
        }
        let Some(id) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let icon_hash = parts.next().unwrap_or("");
        let is_launcher = parts.next().unwrap_or("0") == "1";

        let icon_url = if icon_hash.is_empty() {
            None
        } else {
            Some(format!(
                "https://cdn.discordapp.com/app-icons/{id}/{icon_hash}.png?size=512"
            ))
        };

        let entry = CatalogEntry {
            id: id.to_string(),
            name: name.to_string(),
            icon_url,
        };

        if !is_launcher {
            return Some(entry);
        }
        if best.is_none() {
            best = Some(entry);
        }
    }

    best
}

fn sanitize_tsv(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' | '\r' | '\n' => ' ',
            _ => c,
        })
        .collect()
}

fn cache_dir_file(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn cache_path() -> PathBuf {
    cache_dir_file("discord_catalog.tsv")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}