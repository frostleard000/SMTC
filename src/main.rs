#![windows_subsystem = "windows"]

mod autostart;
mod catalog;
mod config;
mod cover;
mod creative;
mod discord_ipc;
mod i18n;
mod lyrics;
mod lyrics_ui;
mod smtc;
mod tray;
mod ui;
mod uploader;

use catalog::DiscordCatalog;
use config::{Config, PriorityMode};
use cover::CoverCache;
use creative::{AppInfo, CreativeScan, ScreenshotTarget};
use discord_ipc::{ActivityKind, ConnectOutcome, DiscordIpc, PresencePayload};
use i18n::pick;
use lyrics::{LyricsEngine, LyricsQuery};
use lyrics_ui::{LyricsSharedState, LyricsVisualSettings, LyricsWindowHandle};
use smtc::{SmtcWatcher, WorkerMsg};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use ui::{RpcConnState, UiStatus, WindowHandle};
use uploader::MediaUploader;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_OBJECT_NAMECHANGE, EVENT_SYSTEM_FOREGROUND, GetMessageW,
    IsDialogMessageW, MSG, OBJID_WINDOW, TranslateMessage, WINEVENT_OUTOFCONTEXT,
};

static HOOK_TX: OnceLock<Sender<WorkerMsg>> = OnceLock::new();

fn trim_working_set() {
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    if event == EVENT_OBJECT_NAMECHANGE && (id_object != OBJID_WINDOW.0 || id_child != 0) {
        return;
    }
    let _ = hwnd;
    if let Some(tx) = HOOK_TX.get() {
        let _ = tx.send(WorkerMsg::AeUpdated);
    }
}

fn lyrics_settings_from_cfg(cfg: &Config) -> LyricsVisualSettings {
    LyricsVisualSettings {
        lang: cfg.language,
        font_size: cfg.lyrics_font_size.clamp(16, 60),
        align: cfg.lyrics_align,
        word_sync: cfg.lyrics_word_sync,
        frameless: cfg.lyrics_frameless,
        topmost: cfg.lyrics_topmost,
        dim: cfg.lyrics_dim,
        offset_ms: cfg.lyrics_offset_ms,
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _sta = windows::core::init_sta();

    let config_path = Config::path_next_to_exe();
    let initial_config = Config::load_or_create(&config_path);
    let initial_lang = initial_config.language;

    let (tx, rx) = mpsc::channel::<WorkerMsg>();
    let _ = HOOK_TX.set(tx.clone());

    let ui_status = Arc::new(Mutex::new(UiStatus {
        rpc: RpcConnState::WaitingDiscord,
        primary_line: pick(
            initial_lang,
            "Пауза / ничего не играет",
            "Paused / nothing playing",
        )
        .to_string(),
        secondary_line: String::new(),
    }));
    let screen_target = Arc::new(Mutex::new(ScreenshotTarget::Off));
    let lyrics_shared = Arc::new(Mutex::new(LyricsSharedState::new(lyrics_settings_from_cfg(
        &initial_config,
    ))));

    let (cached_catalog, catalog_expired) = DiscordCatalog::check_needs_refresh();
    let catalog_shared = Arc::new(Mutex::new(cached_catalog));

    let lyrics_handle = match lyrics_ui::create_lyrics_window(lyrics_shared.clone()) {
        Ok(h) => h,
        Err(_) => return,
    };

    let ui_handle = match ui::create_main_window(
        config_path.clone(),
        &initial_config,
        ui_status.clone(),
        screen_target.clone(),
        lyrics_handle,
        tx.clone(),
    ) {
        Ok(h) => h,
        Err(_) => {
            lyrics_handle.destroy();
            return;
        }
    };

    if initial_config.auto_discord_catalog && catalog_expired {
        let cat_ref = catalog_shared.clone();
        let tx_cat = tx.clone();
        let _ = thread::Builder::new()
            .name("discord-catalog-loader".into())
            .spawn(move || {
                if DiscordCatalog::fetch_and_save() {
                    if let Ok(mut guard) = cat_ref.lock() {
                        guard.clear_hot_cache();
                    }
                    trim_working_set();
                    let _ = tx_cat.send(WorkerMsg::RefreshNow);
                }
            });
    }

    let hook_fg = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let hook_name = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_NAMECHANGE,
            EVENT_OBJECT_NAMECHANGE,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };

    let (lyrics_tx, lyrics_rx) = mpsc::channel::<Option<LyricsQuery>>();
    let lyrics_worker_shared = lyrics_shared.clone();
    let lyrics_thread = thread::Builder::new()
        .name("smtc-lyrics-fetcher".into())
        .spawn(move || run_lyrics_fetcher(lyrics_rx, lyrics_worker_shared, lyrics_handle))
        .expect("failed to spawn lyrics thread");

    let worker_tx = tx.clone();
    let worker_cfg_path = config_path.clone();
    let worker_status = ui_status.clone();
    let worker_screen = screen_target.clone();
    let worker_lyrics_shared = lyrics_shared.clone();
    let worker_cat = catalog_shared.clone();
    let worker_handle = thread::Builder::new()
        .name("smtc-rpc-worker".into())
        .spawn(move || {
            run_worker(
                worker_cfg_path,
                initial_config,
                worker_status,
                worker_screen,
                worker_lyrics_shared,
                worker_cat,
                lyrics_tx,
                ui_handle,
                lyrics_handle,
                worker_tx,
                rx,
            )
        })
        .expect("failed to spawn worker thread");

    let _tray_icon = match tray::setup_tray(config_path, ui_handle, tx.clone(), initial_lang) {
        Ok(icon) => icon,
        Err(_) => {
            let _ = tx.send(WorkerMsg::Shutdown);
            ui_handle.destroy();
            lyrics_handle.destroy();
            let _ = worker_handle.join();
            let _ = lyrics_thread.join();
            return;
        }
    };

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            if !IsDialogMessageW(ui_handle.hwnd(), &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe {
        if !hook_fg.is_invalid() {
            let _ = UnhookWinEvent(hook_fg);
        }
        if !hook_name.is_invalid() {
            let _ = UnhookWinEvent(hook_name);
        }
    }

    let _ = tx.send(WorkerMsg::Shutdown);
    drop(_tray_icon);
    ui_handle.destroy();
    lyrics_handle.destroy();
    let _ = worker_handle.join();
    let _ = lyrics_thread.join();
}

fn run_lyrics_fetcher(
    rx: Receiver<Option<LyricsQuery>>,
    shared: Arc<Mutex<LyricsSharedState>>,
    lyrics_handle: LyricsWindowHandle,
) {
    let mut engine = LyricsEngine::new();

    while let Ok(first) = rx.recv() {
        let mut latest = first;
        while let Ok(newer) = rx.try_recv() {
            latest = newer;
        }

        let Some(query) = latest else {
            break;
        };

        let fetched = engine.fetch(&query);

        if let Ok(mut guard) = shared.lock() {
            let same_track = guard.title.eq_ignore_ascii_case(&query.title)
                && guard.artist.eq_ignore_ascii_case(&query.artist);
            if same_track {
                guard.loading = false;
                guard.lyrics = fetched;
            }
        }
        lyrics_handle.notify_data();
        trim_working_set();
    }
}

enum ActiveMode {
    None,
    Music,
    App,
}

struct AppState {
    config_path: PathBuf,
    config: Config,
    ipc: DiscordIpc,
    covers: CoverCache,
    uploader: MediaUploader,
    catalog: Arc<Mutex<DiscordCatalog>>,
    rejected_auto_ids: HashSet<String>,
    last_sent: Option<PresencePayload>,
    need_reconnect: bool,
    periodic_refresh: bool,
    session_starts: HashMap<String, i64>,
    last_focused_exe: Option<String>,
    last_lyrics_key: String,
    ui_status: Arc<Mutex<UiStatus>>,
    screen_target: Arc<Mutex<ScreenshotTarget>>,
    lyrics_shared: Arc<Mutex<LyricsSharedState>>,
    lyrics_tx: Sender<Option<LyricsQuery>>,
    ui_handle: WindowHandle,
    lyrics_handle: LyricsWindowHandle,
}

impl AppState {
    fn set_ui(&self, rpc: RpcConnState, primary: String, secondary: String) {
        if let Ok(mut guard) = self.ui_status.lock() {
            guard.rpc = rpc;
            guard.primary_line = primary;
            guard.secondary_line = secondary;
        }
        self.ui_handle.notify_status();
    }

    fn update_lyrics_playback(&mut self, music_snap: &Option<smtc::MediaSnapshot>) {
        let mut need_fetch: Option<LyricsQuery> = None;

        if let Ok(mut guard) = self.lyrics_shared.lock() {
            guard.settings = lyrics_settings_from_cfg(&self.config);

            if let Some(snap) = music_snap {
                let key = format!(
                    "{:?}\0{}\0{}",
                    self.config.lyrics_preset,
                    snap.artist.trim().to_lowercase(),
                    snap.title.trim().to_lowercase()
                );

                guard.title = snap.title.clone();
                guard.artist = snap.artist.clone();
                guard.is_playing = true;

                if let Some((start_ms, dur_ms)) = snap.timeline_ms {
                    guard.start_unix_ms = start_ms;
                    guard.duration_ms = dur_ms;
                } else {
                    guard.start_unix_ms = 0;
                    guard.duration_ms = 0;
                }

                if self.last_lyrics_key != key {
                    self.last_lyrics_key = key;
                    guard.loading = true;
                    guard.lyrics = None;
                    need_fetch = Some(LyricsQuery {
                        artist: snap.artist.clone(),
                        title: snap.title.clone(),
                        album: snap.album.clone(),
                        duration_sec: snap.timeline_ms.map(|(_, d)| d / 1000),
                        preset: self.config.lyrics_preset,
                        betterlyrics_key: self.config.betterlyrics_api_key.clone(),
                    });
                }
            } else {
                guard.is_playing = false;
                guard.loading = false;
            }
        }

        if let Some(q) = need_fetch {
            let _ = self.lyrics_tx.send(Some(q));
        }
        self.lyrics_handle.notify_data();
    }

    fn pick_active_app(&self, scan: &CreativeScan) -> Option<AppInfo> {
        if let Some(fg) = &self.last_focused_exe {
            if let Some(app) = scan.apps.iter().find(|a| a.exe_name.eq_ignore_ascii_case(fg)) {
                return Some(app.clone());
            }
            if let Some(other) = &scan.foreground_other
                && other.exe_name.eq_ignore_ascii_case(fg)
            {
                return Some(other.clone());
            }
        }
        scan.apps
            .first()
            .cloned()
            .or_else(|| scan.foreground_other.clone())
    }

    fn resolve_app_identity(
        &self,
        exe_name: &str,
        smtc_app_id: Option<&str>,
    ) -> (String, bool, Option<String>, Option<String>) {
        let base_id = self.config.client_id.trim().to_string();
        let mut official_name = None;
        let mut official_icon = None;
        let mut catalog_id = None;

        if self.config.auto_discord_catalog
            && let Ok(mut cat) = self.catalog.lock()
        {
            let entry = if let Some(smtc_id) = smtc_app_id {
                cat.find_for_smtc(smtc_id)
            } else {
                cat.find_by_exe(exe_name)
            };
            if let Some(e) = entry {
                official_name = Some(e.name);
                official_icon = e.icon_url;
                if !self.rejected_auto_ids.contains(&e.id) {
                    catalog_id = Some(e.id);
                }
            }
        }

        if let Some(custom) = self.config.custom_id_for_exe(exe_name) {
            return (custom.to_string(), false, official_name, official_icon);
        }

        if let Some(auto_id) = catalog_id {
            return (auto_id, true, official_name, official_icon);
        }

        (base_id, false, official_name, official_icon)
    }

    fn sync(&mut self, watcher: &mut SmtcWatcher) {
        let lang = self.config.language;
        let (music_snap, ignored_app) = watcher.read_current_media(
            &self.config.ignored_apps,
            self.config.fallback_to_other_sessions,
        );

        self.update_lyrics_playback(&music_snap);

        let scan = if self.config.priority_mode != PriorityMode::MusicOnly {
            creative::scan_apps(
                self.ui_handle.hwnd(),
                self.config.detect_all_apps,
                &self.config.ignored_apps,
                lang,
            )
        } else {
            CreativeScan::default()
        };

        let now_sec = smtc::now_unix_ms() / 1000;
        let mut alive_exes: HashSet<String> = scan
            .apps
            .iter()
            .map(|a| a.exe_name.to_lowercase())
            .collect();
        if let Some(o) = &scan.foreground_other {
            alive_exes.insert(o.exe_name.to_lowercase());
        }
        self.session_starts.retain(|k, _| alive_exes.contains(k));
        for exe in alive_exes {
            self.session_starts.entry(exe).or_insert(now_sec);
        }

        if let Some(fg) = &scan.focused_exe {
            self.last_focused_exe = Some(fg.clone());
        } else if let Some(prev) = &self.last_focused_exe
            && !scan.apps.iter().any(|a| a.exe_name.eq_ignore_ascii_case(prev))
        {
            self.last_focused_exe = scan.apps.first().map(|a| a.exe_name.to_lowercase());
        }

        let active_app = self.pick_active_app(&scan);
        let app_suffix = match &active_app {
            Some(app) if self.config.show_creative_ram && app.ram_mb > 0 => format!(
                "{}: {} ({})",
                app.kind.map(|k| k.short_name()).unwrap_or(&app.display_name),
                app.project_name,
                creative::format_ram(app.ram_mb)
            ),
            Some(app) => format!(
                "{}: {}",
                app.kind.map(|k| k.short_name()).unwrap_or(&app.display_name),
                app.project_name
            ),
            None => String::new(),
        };

        let screen_tgt = self
            .screen_target
            .lock()
            .map(|t| t.clone())
            .unwrap_or(ScreenshotTarget::Off);
        let screen_active = screen_tgt != ScreenshotTarget::Off;
        let screen_shot =
            creative::resolve_screenshot_hwnd(&screen_tgt, self.ui_handle.hwnd())
                .and_then(|(hwnd, title)| {
                    self.uploader
                        .capture_and_upload_window(hwnd)
                        .map(|url| (url, title))
                });

        let music_ready = music_snap.is_some() && self.config.is_valid_client_id();
        let app_ready = active_app.is_some() && self.config.is_valid_client_id();

        let mode = match self.config.priority_mode {
            PriorityMode::MusicFirst => {
                if music_ready {
                    ActiveMode::Music
                } else if app_ready {
                    ActiveMode::App
                } else {
                    ActiveMode::None
                }
            }
            PriorityMode::AppsFirst => {
                if app_ready {
                    ActiveMode::App
                } else if music_ready {
                    ActiveMode::Music
                } else {
                    ActiveMode::None
                }
            }
            PriorityMode::AppsOnly => {
                if app_ready {
                    ActiveMode::App
                } else {
                    ActiveMode::None
                }
            }
            PriorityMode::MusicOnly => {
                if music_ready {
                    ActiveMode::Music
                } else {
                    ActiveMode::None
                }
            }
        };

        match mode {
            ActiveMode::App => {
                let app = active_app.expect("checked app_ready");
                let (target_id, is_auto_id, official_name, official_icon) =
                    self.resolve_app_identity(&app.exe_name, None);

                let app_title = official_name.unwrap_or_else(|| app.display_name.clone());
                let icon_url = official_icon
                    .or_else(|| self.uploader.get_or_upload_exe_icon(&app.exe_path));

                let (large_image, large_text, small_image, small_text) =
                    if let Some((scr_url, scr_title)) = screen_shot {
                        (Some(scr_url), scr_title, icon_url, app_title.clone())
                    } else {
                        (icon_url, app_title.clone(), None, String::new())
                    };

                let details = format!("{app_title} · {}", app.project_name);
                let state_str = if self.config.show_creative_ram && app.ram_mb > 0 {
                    format!("RAM: {}", creative::format_ram(app.ram_mb))
                } else {
                    app.project_name.clone()
                };

                let session_start = self
                    .session_starts
                    .get(&app.exe_name.to_lowercase())
                    .copied();

                let payload = PresencePayload {
                    kind: ActivityKind::Playing,
                    status_display_type: self.config.status_display_mode.as_ipc_int(),
                    details: details.clone(),
                    state: state_str.clone(),
                    large_image,
                    large_text,
                    small_image,
                    small_text,
                    timestamps: session_start.map(|s| (s, None)),
                };

                let secondary = if let Some(m) = &music_snap {
                    format!(
                        "{state_str} · {}: {}",
                        pick(lang, "Музыка", "Music"),
                        m.title.trim()
                    )
                } else {
                    state_str
                };

                self.periodic_refresh = self.config.show_creative_ram || screen_active;
                self.push_with_fallback(
                    target_id,
                    is_auto_id,
                    payload,
                    RpcConnState::ConnectedApp(app_title),
                    details,
                    secondary,
                );
            }

            ActiveMode::Music => {
                let snap = music_snap.expect("checked music_ready");
                let (target_id, is_auto_id, _, smtc_official_icon) =
                    self.resolve_app_identity(&snap.app_id, Some(&snap.app_id));

                let cover_url = if self.config.show_cover {
                    self.covers.get_cover(
                        &snap.artist,
                        &snap.title,
                        snap.thumbnail_bytes.as_deref(),
                        &self.uploader,
                    )
                } else {
                    None
                };

                let timestamps = if self.config.show_timestamps {
                    snap.timestamps.map(|(s, e)| (s, Some(e)))
                } else {
                    None
                };

                let (small_image, small_text) = if let Some(app) = &active_app {
                    let (_, _, cat_name, cat_icon) =
                        self.resolve_app_identity(&app.exe_name, None);
                    let name = cat_name.unwrap_or_else(|| app.display_name.clone());
                    let icon = cat_icon
                        .or_else(|| self.uploader.get_or_upload_exe_icon(&app.exe_path));
                    let txt = if self.config.show_creative_ram && app.ram_mb > 0 {
                        format!(
                            "{}: {} ({})",
                            name,
                            app.project_name,
                            creative::format_ram(app.ram_mb)
                        )
                    } else {
                        format!("{}: {}", name, app.project_name)
                    };
                    (icon, txt)
                } else {
                    (smtc_official_icon, snap.app_id.clone())
                };

                let (large_image, large_text) = if let Some((scr_url, scr_title)) = screen_shot {
                    (Some(scr_url), scr_title)
                } else {
                    (cover_url, snap.album.clone())
                };

                let primary = if snap.artist.trim().is_empty() {
                    snap.title.clone()
                } else {
                    format!("{} — {}", snap.artist.trim(), snap.title.trim())
                };
                let src_base = if snap.app_id.trim().is_empty() {
                    pick(lang, "Плеер", "Player").to_string()
                } else {
                    snap.app_id.clone()
                };
                let secondary = if app_suffix.is_empty() {
                    src_base
                } else {
                    format!("{src_base} · {app_suffix}")
                };

                let payload = PresencePayload {
                    kind: ActivityKind::Listening,
                    status_display_type: self.config.status_display_mode.as_ipc_int(),
                    details: snap.title,
                    state: snap.artist,
                    large_image,
                    large_text,
                    small_image,
                    small_text,
                    timestamps,
                };

                self.periodic_refresh =
                    screen_active || (self.config.show_creative_ram && active_app.is_some());
                self.push_with_fallback(
                    target_id,
                    is_auto_id,
                    payload,
                    RpcConnState::ConnectedMusic,
                    primary,
                    secondary,
                );
            }

            ActiveMode::None => {
                if let Some((scr_url, scr_title)) = screen_shot
                    && self.config.is_valid_client_id()
                {
                    let target_id = self.config.client_id.trim().to_string();
                    let payload = PresencePayload {
                        kind: ActivityKind::Playing,
                        status_display_type: 2,
                        details: scr_title.clone(),
                        state: pick(lang, "Трансляция окна", "Window stream").to_string(),
                        large_image: Some(scr_url),
                        large_text: scr_title.clone(),
                        small_image: None,
                        small_text: String::new(),
                        timestamps: None,
                    };
                    self.periodic_refresh = true;
                    self.push_with_fallback(
                        target_id,
                        false,
                        payload,
                        RpcConnState::ConnectedApp(
                            pick(lang, "Скрин окна", "Window capture").to_string(),
                        ),
                        scr_title,
                        pick(lang, "Трансляция окна", "Window stream").to_string(),
                    );
                    return;
                }

                self.periodic_refresh = screen_active;
                if self.last_sent.is_some() || self.ipc.is_connected() {
                    let _ = self.ipc.clear_activity();
                    self.last_sent = None;
                }
                self.need_reconnect = false;

                let primary = if let Some(ign) = ignored_app {
                    format!("{}: {ign}", pick(lang, "Игнорируется", "Ignored"))
                } else {
                    pick(lang, "Пауза / ничего не играет", "Paused / nothing playing").to_string()
                };

                let rpc = if !self.config.is_valid_client_id() {
                    RpcConnState::MissingClientId
                } else {
                    RpcConnState::WaitingDiscord
                };

                self.set_ui(rpc, primary, app_suffix);
            }
        }
    }

    fn push_with_fallback(
        &mut self,
        target_id: String,
        is_auto_id: bool,
        payload: PresencePayload,
        connected_state: RpcConnState,
        primary: String,
        secondary: String,
    ) {
        match self.try_send_with_id(&target_id, &payload) {
            Ok(()) => {
                self.need_reconnect = false;
                self.set_ui(connected_state, primary, secondary);
            }
            Err(SendErr::NotRunning) => {
                self.need_reconnect = true;
                self.set_ui(RpcConnState::WaitingDiscord, primary, secondary);
            }
            Err(SendErr::Rejected(err)) => {
                let fallback_id = self.config.client_id.trim().to_string();
                if is_auto_id && target_id != fallback_id {
                    self.rejected_auto_ids.insert(target_id);
                    match self.try_send_with_id(&fallback_id, &payload) {
                        Ok(()) => {
                            self.need_reconnect = false;
                            self.set_ui(connected_state, primary, secondary);
                            return;
                        }
                        Err(SendErr::NotRunning) => {
                            self.need_reconnect = true;
                            self.set_ui(RpcConnState::WaitingDiscord, primary, secondary);
                            return;
                        }
                        Err(SendErr::Rejected(err2)) => {
                            self.need_reconnect = true;
                            self.set_ui(RpcConnState::Error(err2), primary, secondary);
                            return;
                        }
                    }
                }
                self.need_reconnect = true;
                self.set_ui(RpcConnState::Error(err), primary, secondary);
            }
        }
    }

    fn try_send_with_id(
        &mut self,
        target_id: &str,
        payload: &PresencePayload,
    ) -> Result<(), SendErr> {
        if self.ipc.client_id() != target_id {
            self.ipc.switch_client_id(target_id);
            self.last_sent = None;
        }

        if self.ipc.is_connected()
            && self
                .last_sent
                .as_ref()
                .is_some_and(|prev| prev.visually_matches(payload))
        {
            return Ok(());
        }

        match self.ipc.ensure_connected() {
            ConnectOutcome::Connected => {}
            ConnectOutcome::NotRunning => {
                self.last_sent = None;
                return Err(SendErr::NotRunning);
            }
            ConnectOutcome::Rejected(err) => {
                self.last_sent = None;
                return Err(SendErr::Rejected(err));
            }
        }

        match self.ipc.set_activity(payload) {
            Ok(()) => {
                self.last_sent = Some(payload.clone());
                Ok(())
            }
            Err(err) => {
                self.last_sent = None;
                Err(SendErr::Rejected(err))
            }
        }
    }
}

enum SendErr {
    NotRunning,
    Rejected(String),
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    config_path: PathBuf,
    initial_config: Config,
    ui_status: Arc<Mutex<UiStatus>>,
    screen_target: Arc<Mutex<ScreenshotTarget>>,
    lyrics_shared: Arc<Mutex<LyricsSharedState>>,
    catalog: Arc<Mutex<DiscordCatalog>>,
    lyrics_tx: Sender<Option<LyricsQuery>>,
    ui_handle: WindowHandle,
    lyrics_handle: LyricsWindowHandle,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
) {
    let _ = windows::core::init_mta();

    let mut watcher = loop {
        match SmtcWatcher::new(tx.clone()) {
            Ok(w) => break w,
            Err(_) => match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(WorkerMsg::Shutdown) => {
                    let _ = lyrics_tx.send(None);
                    return;
                }
                _ => continue,
            },
        }
    };

    let mut state = AppState {
        config_path,
        config: initial_config,
        ipc: DiscordIpc::new(String::new()),
        covers: CoverCache::new(),
        uploader: MediaUploader::new(),
        catalog,
        rejected_auto_ids: HashSet::new(),
        last_sent: None,
        need_reconnect: false,
        periodic_refresh: false,
        session_starts: HashMap::new(),
        last_focused_exe: None,
        last_lyrics_key: String::new(),
        ui_status,
        screen_target,
        lyrics_shared,
        lyrics_tx: lyrics_tx.clone(),
        ui_handle,
        lyrics_handle,
    };
    state.ipc.switch_client_id(state.config.client_id.trim());
    state.sync(&mut watcher);
    trim_working_set();

    loop {
        let wait_dur = if state.need_reconnect {
            Some(Duration::from_secs(5))
        } else if state.periodic_refresh {
            Some(Duration::from_secs(15))
        } else {
            None
        };

        let first = match wait_dur {
            Some(dur) => match rx.recv_timeout(dur) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    state.sync(&mut watcher);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => break,
            },
        };

        let mut should_shutdown = false;
        let mut should_restart = false;
        let mut lyrics_changed = false;
        let mut invalidate_shot = false;

        match first {
            WorkerMsg::Shutdown => should_shutdown = true,
            WorkerMsg::RestartRpc => should_restart = true,
            WorkerMsg::LyricsSettingsUpdated => lyrics_changed = true,
            WorkerMsg::RefreshNow => invalidate_shot = true,
            WorkerMsg::SessionChanged
            | WorkerMsg::MediaUpdated
            | WorkerMsg::TimelineUpdated
            | WorkerMsg::AeUpdated => {}
        }

        if !should_shutdown && !should_restart {
            let deadline = Instant::now() + Duration::from_millis(120);
            while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(rem) {
                    Ok(WorkerMsg::Shutdown) => {
                        should_shutdown = true;
                        break;
                    }
                    Ok(WorkerMsg::RestartRpc) => should_restart = true,
                    Ok(WorkerMsg::LyricsSettingsUpdated) => lyrics_changed = true,
                    Ok(WorkerMsg::RefreshNow) => invalidate_shot = true,
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        should_shutdown = true;
                        break;
                    }
                }
            }
        }

        if should_shutdown {
            let _ = state.ipc.clear_activity();
            state.ipc.close();
            let _ = state.lyrics_tx.send(None);
            break;
        }

        if should_restart {
            let _ = state.ipc.clear_activity();
            state.ipc.close();
            state.config = Config::load_or_create(&state.config_path);
            state.last_sent = None;
            state.need_reconnect = false;
            state.last_lyrics_key.clear();
            state.uploader.invalidate_screenshot_cache();
            state.sync(&mut watcher);
            state.lyrics_handle.apply_settings();
            trim_working_set();
            continue;
        }

        if lyrics_changed {
            let prev_preset = state.config.lyrics_preset;
            let prev_lang = state.config.language;
            state.config = Config::load_or_create(&state.config_path);
            if state.config.lyrics_preset != prev_preset {
                state.last_lyrics_key.clear();
            }
            if let Ok(mut guard) = state.lyrics_shared.lock() {
                guard.settings = lyrics_settings_from_cfg(&state.config);
            }
            state.lyrics_handle.apply_settings();
            if state.config.lyrics_preset != prev_preset || state.config.language != prev_lang {
                state.sync(&mut watcher);
            }
            continue;
        }

        if invalidate_shot {
            state.uploader.invalidate_screenshot_cache();
        }

        state.sync(&mut watcher);
    }
}