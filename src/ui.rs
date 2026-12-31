use crate::autostart;
use crate::config::{
    Config, LyricsAlign, LyricsDimLevel, LyricsProviderPreset, PriorityMode, StatusDisplayMode,
};
use crate::creative::{self, ScreenshotTarget};
use crate::i18n::{Lang, pick};
use crate::lyrics_ui::LyricsWindowHandle;
use crate::smtc::WorkerMsg;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontIndirectW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FF_DONTCARE, FillRect,
    HBRUSH, HDC, HFONT, InvalidateRect, LOGFONTW, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID,
    RoundRect, SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, ES_AUTOHSCROLL, GWL_EXSTYLE, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, KillTimer,
    LWA_ALPHA, LoadCursorW, LoadIconW, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassExW,
    SW_HIDE, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx, WM_APP, WM_CLOSE, WM_CTLCOLOREDIT, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WM_TIMER, WNDCLASSEXW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_LAYERED, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

pub const WM_APP_STATUS: u32 = WM_APP + 1;
pub const WM_APP_SHOW: u32 = WM_APP + 2;

const TIMER_SAVED_ID: usize = 1;
const TIMER_ANIM_ID: usize = 2;

const COL_BG: COLORREF = COLORREF(0x0000_0000);         // #000000
const COL_SIDE: COLORREF = COLORREF(0x0005_0505);       // #050505
const COL_CARD: COLORREF = COLORREF(0x0009_0808);       // #080809
const COL_CARD_INNER: COLORREF = COLORREF(0x0011_0F0F); // #0F0F11
const COL_BORDER: COLORREF = COLORREF(0x0026_2222);     // #222226
const COL_DIVIDER: COLORREF = COLORREF(0x001C_1919);    // #19191C
const COL_WHITE: COLORREF = COLORREF(0x00FF_FFFF);      // #FFFFFF
const COL_WHITE_HOV: COLORREF = COLORREF(0x00DC_D8D8);  // #D8D8DC
const COL_BLACK: COLORREF = COLORREF(0x0000_0000);      // #000000
const COL_MUTED: COLORREF = COLORREF(0x0092_8B8B);      // #8B8B92
const COL_BTN_SEC: COLORREF = COLORREF(0x0014_1212);    // #121214
const COL_BTN_HOV: COLORREF = COLORREF(0x0022_1F1F);    // #1F1F22
const COL_GREEN: COLORREF = COLORREF(0x005E_C522);      // #22C55E
const COL_AMBER: COLORREF = COLORREF(0x000B_9EF5);      // #F59E0B
const COL_RED: COLORREF = COLORREF(0x0044_44EF);        // #EF4444
const COL_PILL_OFF: COLORREF = COLORREF(0x0032_2D2D);   // #2D2D32

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcConnState {
    MissingClientId,
    WaitingDiscord,
    ConnectedMusic,
    ConnectedApp(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct UiStatus {
    pub rpc: RpcConnState,
    pub primary_line: String,
    pub secondary_line: String,
}

impl Default for UiStatus {
    fn default() -> Self {
        Self {
            rpc: RpcConnState::WaitingDiscord,
            primary_line: String::new(),
            secondary_line: String::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct WindowHandle(pub isize);

impl WindowHandle {
    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    pub fn notify_status(self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_APP_STATUS, WPARAM(0), LPARAM(0));
        }
    }

    pub fn show(self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_APP_SHOW, WPARAM(0), LPARAM(0));
        }
    }

    pub fn destroy(self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitZone {
    None,
    BtnScreenPicker,
    RowLanguage,
    RowPriority,
    RowStatusDisplay,
    ToggleCatalog,
    ToggleDetectAll,
    ToggleCreativeRam,
    ToggleCover,
    ToggleTime,
    ToggleFallback,
    ToggleAutostart,
    ToggleStartMin,
    BtnSave,
    BtnTray,
    SideLyricsOpen,
    SideLyricsFull,
    SideLyricsGear,
    DrawerPreset,
    DrawerWordSync,
    DrawerFrameless,
    DrawerTopmost,
    DrawerAlign,
    DrawerDim,
    DrawerFontMinus,
    DrawerFontPlus,
    DrawerOffsetMinus,
    DrawerOffsetPlus,
    DrawerOpenMini,
    DrawerOpenFull,
}

struct WindowData {
    config_path: PathBuf,
    tx: Sender<WorkerMsg>,
    status: Arc<Mutex<UiStatus>>,
    screen_target: Arc<Mutex<ScreenshotTarget>>,
    lyrics_hwnd: LyricsWindowHandle,
    dpi: u32,
    style: WINDOW_STYLE,
    drawer_open: bool,

    lang: Lang,
    username: String,
    open_anim_start: Option<Instant>,
    welcome_start: Option<Instant>,
    base_win_y: i32,
    layered_active: bool,
    anim_timer_running: bool,
    toggle_anim: [f32; 11],

    edit_client_id: HWND,
    edit_ignored: HWND,
    edit_blyrics_key: HWND,

    priority_mode: PriorityMode,
    status_display_mode: StatusDisplayMode,
    auto_discord_catalog: bool,
    detect_all_apps: bool,
    show_creative_ram: bool,
    show_cover: bool,
    show_timestamps: bool,
    fallback_to_other_sessions: bool,
    autostart: bool,
    start_minimized: bool,
    preserved_app_client_ids: HashMap<String, String>,

    lyrics_preset: LyricsProviderPreset,
    lyrics_font_size: i32,
    lyrics_align: LyricsAlign,
    lyrics_word_sync: bool,
    lyrics_frameless: bool,
    lyrics_topmost: bool,
    lyrics_dim: LyricsDimLevel,
    lyrics_offset_ms: i64,

    hover: HitZone,
    just_saved: bool,
    bg_brush: HBRUSH,
    card_brush: HBRUSH,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
}

impl WindowData {
    fn s(&self, px: i32) -> i32 {
        (px * self.dpi as i32 + 48) / 96
    }

    fn rect_status_card(&self) -> RECT {
        RECT { left: self.s(16), top: self.s(14), right: self.s(364), bottom: self.s(96) }
    }

    fn rect_id_card(&self) -> RECT {
        RECT { left: self.s(16), top: self.s(106), right: self.s(364), bottom: self.s(212) }
    }

    fn rect_client_box(&self) -> RECT {
        RECT { left: self.s(26), top: self.s(128), right: self.s(354), bottom: self.s(154) }
    }

    fn rect_screen_btn(&self) -> RECT {
        RECT { left: self.s(26), top: self.s(174), right: self.s(354), bottom: self.s(202) }
    }

    fn rect_settings_card(&self) -> RECT {
        RECT { left: self.s(16), top: self.s(220), right: self.s(364), bottom: self.s(492) }
    }

    fn row_rect(&self, top_px: i32) -> RECT {
        RECT {
            left: self.s(26),
            top: self.s(top_px),
            right: self.s(354),
            bottom: self.s(top_px + 22),
        }
    }

    fn rect_row_language(&self) -> RECT { self.row_rect(224) }
    fn rect_row_priority(&self) -> RECT { self.row_rect(247) }
    fn rect_row_status_disp(&self) -> RECT { self.row_rect(270) }
    fn rect_toggle_catalog(&self) -> RECT { self.row_rect(298) }
    fn rect_toggle_detect_all(&self) -> RECT { self.row_rect(321) }
    fn rect_toggle_creative_ram(&self) -> RECT { self.row_rect(344) }
    fn rect_toggle_cover(&self) -> RECT { self.row_rect(367) }
    fn rect_toggle_time(&self) -> RECT { self.row_rect(390) }
    fn rect_toggle_fallback(&self) -> RECT { self.row_rect(413) }
    fn rect_toggle_autostart(&self) -> RECT { self.row_rect(441) }
    fn rect_toggle_start_min(&self) -> RECT { self.row_rect(464) }

    fn rect_ignored_box(&self) -> RECT {
        RECT { left: self.s(16), top: self.s(515), right: self.s(364), bottom: self.s(543) }
    }

    fn rect_btn_save(&self) -> RECT {
        RECT { left: self.s(16), top: self.s(555), right: self.s(254), bottom: self.s(590) }
    }

    fn rect_btn_tray(&self) -> RECT {
        RECT { left: self.s(262), top: self.s(555), right: self.s(364), bottom: self.s(590) }
    }

    fn rect_side_lyrics_open(&self) -> RECT {
        RECT { left: self.s(386), top: self.s(14), right: self.s(422), bottom: self.s(124) }
    }

    fn rect_side_lyrics_full(&self) -> RECT {
        RECT { left: self.s(386), top: self.s(132), right: self.s(422), bottom: self.s(176) }
    }

    fn rect_side_lyrics_gear(&self) -> RECT {
        RECT { left: self.s(386), top: self.s(184), right: self.s(422), bottom: self.s(228) }
    }

    fn rect_drawer_preset(&self) -> RECT {
        RECT { left: self.s(444), top: self.s(56), right: self.s(692), bottom: self.s(86) }
    }

    fn rect_drawer_key_box(&self) -> RECT {
        RECT { left: self.s(444), top: self.s(112), right: self.s(692), bottom: self.s(142) }
    }

    fn drawer_row(&self, top_px: i32) -> RECT {
        RECT {
            left: self.s(444),
            top: self.s(top_px),
            right: self.s(692),
            bottom: self.s(top_px + 26),
        }
    }

    fn rect_drawer_word_sync(&self) -> RECT { self.drawer_row(156) }
    fn rect_drawer_frameless(&self) -> RECT { self.drawer_row(186) }
    fn rect_drawer_topmost(&self) -> RECT { self.drawer_row(216) }
    fn rect_drawer_align(&self) -> RECT { self.drawer_row(246) }
    fn rect_drawer_dim(&self) -> RECT { self.drawer_row(276) }

    fn rect_drawer_font_minus(&self) -> RECT {
        RECT { left: self.s(616), top: self.s(310), right: self.s(648), bottom: self.s(336) }
    }
    fn rect_drawer_font_plus(&self) -> RECT {
        RECT { left: self.s(658), top: self.s(310), right: self.s(690), bottom: self.s(336) }
    }

    fn rect_drawer_off_minus(&self) -> RECT {
        RECT { left: self.s(616), top: self.s(346), right: self.s(648), bottom: self.s(372) }
    }
    fn rect_drawer_off_plus(&self) -> RECT {
        RECT { left: self.s(658), top: self.s(346), right: self.s(690), bottom: self.s(372) }
    }

    fn rect_drawer_open_mini(&self) -> RECT {
        RECT { left: self.s(444), top: self.s(555), right: self.s(564), bottom: self.s(590) }
    }
    fn rect_drawer_open_full(&self) -> RECT {
        RECT { left: self.s(572), top: self.s(555), right: self.s(692), bottom: self.s(590) }
    }

    fn toggle_targets(&self) -> [bool; 11] {
        [
            self.auto_discord_catalog,
            self.detect_all_apps,
            self.show_creative_ram,
            self.show_cover,
            self.show_timestamps,
            self.fallback_to_other_sessions,
            self.autostart,
            self.start_minimized,
            self.lyrics_word_sync,
            self.lyrics_frameless,
            self.lyrics_topmost,
        ]
    }

    fn start_anim_timer(&mut self, hwnd: HWND) {
        if !self.anim_timer_running {
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ANIM_ID, 16, None);
            }
            self.anim_timer_running = true;
        }
    }

    fn begin_open_animation(&mut self, hwnd: HWND, with_welcome: bool) {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(hwnd, &raw mut r) }.is_ok() {
            self.base_win_y = r.top;
        }
        if !self.layered_active {
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            }
            self.layered_active = true;
        }
        self.open_anim_start = Some(Instant::now());
        if with_welcome {
            self.welcome_start = Some(Instant::now());
        }
        self.start_anim_timer(hwnd);
    }

    fn hit_test(&self, x: i32, y: i32) -> HitZone {
        if pt_in_rect(&self.rect_side_lyrics_open(), x, y) {
            return HitZone::SideLyricsOpen;
        }
        if pt_in_rect(&self.rect_side_lyrics_full(), x, y) {
            return HitZone::SideLyricsFull;
        }
        if pt_in_rect(&self.rect_side_lyrics_gear(), x, y) {
            return HitZone::SideLyricsGear;
        }

        if self.drawer_open {
            if pt_in_rect(&self.rect_drawer_preset(), x, y) {
                return HitZone::DrawerPreset;
            }
            if pt_in_rect(&self.rect_drawer_word_sync(), x, y) {
                return HitZone::DrawerWordSync;
            }
            if pt_in_rect(&self.rect_drawer_frameless(), x, y) {
                return HitZone::DrawerFrameless;
            }
            if pt_in_rect(&self.rect_drawer_topmost(), x, y) {
                return HitZone::DrawerTopmost;
            }
            if pt_in_rect(&self.rect_drawer_align(), x, y) {
                return HitZone::DrawerAlign;
            }
            if pt_in_rect(&self.rect_drawer_dim(), x, y) {
                return HitZone::DrawerDim;
            }
            if pt_in_rect(&self.rect_drawer_font_minus(), x, y) {
                return HitZone::DrawerFontMinus;
            }
            if pt_in_rect(&self.rect_drawer_font_plus(), x, y) {
                return HitZone::DrawerFontPlus;
            }
            if pt_in_rect(&self.rect_drawer_off_minus(), x, y) {
                return HitZone::DrawerOffsetMinus;
            }
            if pt_in_rect(&self.rect_drawer_off_plus(), x, y) {
                return HitZone::DrawerOffsetPlus;
            }
            if pt_in_rect(&self.rect_drawer_open_mini(), x, y) {
                return HitZone::DrawerOpenMini;
            }
            if pt_in_rect(&self.rect_drawer_open_full(), x, y) {
                return HitZone::DrawerOpenFull;
            }
        }

        if pt_in_rect(&self.rect_screen_btn(), x, y) {
            HitZone::BtnScreenPicker
        } else if pt_in_rect(&self.rect_row_language(), x, y) {
            HitZone::RowLanguage
        } else if pt_in_rect(&self.rect_row_priority(), x, y) {
            HitZone::RowPriority
        } else if pt_in_rect(&self.rect_row_status_disp(), x, y) {
            HitZone::RowStatusDisplay
        } else if pt_in_rect(&self.rect_toggle_catalog(), x, y) {
            HitZone::ToggleCatalog
        } else if pt_in_rect(&self.rect_toggle_detect_all(), x, y) {
            HitZone::ToggleDetectAll
        } else if pt_in_rect(&self.rect_toggle_creative_ram(), x, y) {
            HitZone::ToggleCreativeRam
        } else if pt_in_rect(&self.rect_toggle_cover(), x, y) {
            HitZone::ToggleCover
        } else if pt_in_rect(&self.rect_toggle_time(), x, y) {
            HitZone::ToggleTime
        } else if pt_in_rect(&self.rect_toggle_fallback(), x, y) {
            HitZone::ToggleFallback
        } else if pt_in_rect(&self.rect_toggle_autostart(), x, y) {
            HitZone::ToggleAutostart
        } else if pt_in_rect(&self.rect_toggle_start_min(), x, y) {
            HitZone::ToggleStartMin
        } else if pt_in_rect(&self.rect_btn_save(), x, y) {
            HitZone::BtnSave
        } else if pt_in_rect(&self.rect_btn_tray(), x, y) {
            HitZone::BtnTray
        } else {
            HitZone::None
        }
    }

    fn build_config(&self) -> Config {
        let client_id = get_edit_text(self.edit_client_id).trim().to_string();
        let blyrics_key = get_edit_text(self.edit_blyrics_key).trim().to_string();
        let ignored_raw = get_edit_text(self.edit_ignored);
        let ignored_apps: Vec<String> = ignored_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        Config {
            language: self.lang,
            client_id: if client_id.is_empty() {
                "YOUR_DISCORD_CLIENT_ID".to_string()
            } else {
                client_id
            },
            priority_mode: self.priority_mode,
            status_display_mode: self.status_display_mode,
            auto_discord_catalog: self.auto_discord_catalog,
            detect_all_apps: self.detect_all_apps,
            show_cover: self.show_cover,
            show_timestamps: self.show_timestamps,
            fallback_to_other_sessions: self.fallback_to_other_sessions,
            show_creative_ram: self.show_creative_ram,
            start_minimized: self.start_minimized,
            ignored_apps,
            app_client_ids: self.preserved_app_client_ids.clone(),
            lyrics_preset: self.lyrics_preset,
            betterlyrics_api_key: blyrics_key,
            lyrics_font_size: self.lyrics_font_size,
            lyrics_align: self.lyrics_align,
            lyrics_word_sync: self.lyrics_word_sync,
            lyrics_frameless: self.lyrics_frameless,
            lyrics_topmost: self.lyrics_topmost,
            lyrics_dim: self.lyrics_dim,
            lyrics_offset_ms: self.lyrics_offset_ms,
        }
    }

    fn save_and_notify_lyrics(&self, full_restart: bool) {
        let cfg = self.build_config();
        let _ = cfg.save(&self.config_path);
        autostart::set_enabled(self.autostart);
        if full_restart {
            let _ = self.tx.send(WorkerMsg::RestartRpc);
        } else {
            let _ = self.tx.send(WorkerMsg::LyricsSettingsUpdated);
        }
    }
}

pub fn create_main_window(
    config_path: PathBuf,
    initial_config: &Config,
    status: Arc<Mutex<UiStatus>>,
    screen_target: Arc<Mutex<ScreenshotTarget>>,
    lyrics_hwnd: LyricsWindowHandle,
    tx: Sender<WorkerMsg>,
) -> windows::core::Result<WindowHandle> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let dpi = unsafe { GetDpiForSystem() }.max(96);

    let bg_brush = unsafe { CreateSolidBrush(COL_BG) };
    let card_brush = unsafe { CreateSolidBrush(COL_CARD_INNER) };
    let app_icon = unsafe {
        LoadIconW(Some(hinstance.into()), PCWSTR(1usize as *const u16)).unwrap_or_default()
    };

    let class_name = w!("SmtcDiscordRpcBlackWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hIcon: app_icon,
        hIconSm: app_icon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hbrBackground: bg_brush,
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = if initial_config.start_minimized {
        WINDOW_EX_STYLE(0)
    } else {
        WS_EX_LAYERED
    };

    let client_w = (428 * dpi as i32 + 48) / 96;
    let client_h = (606 * dpi as i32 + 48) / 96;
    let mut win_rect = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut win_rect, style, false, ex_style, dpi);
    }

    let init_y = 50;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            w!("SMTC"),
            style,
            120,
            init_y,
            win_rect.right - win_rect.left,
            win_rect.bottom - win_rect.top,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?
    };

    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let caption_col: u32 = COL_BG.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_col).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let border_col: u32 = COL_BORDER.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_col).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }

    let scale = |px: i32| (px * dpi as i32 + 48) / 96;
    let font_title = unsafe { make_font(scale(14), 600) };
    let font_body = unsafe { make_font(scale(13), 400) };
    let font_small = unsafe { make_font(scale(11), 400) };

    let edit_style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    let edit_hidden_style = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);

    let edit_client_id = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            edit_style,
            scale(36),
            scale(132),
            scale(308),
            scale(17),
            Some(hwnd),
            None,
            Some(hinstance.into()),
            None,
        )?
    };

    let edit_ignored = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            edit_style,
            scale(26),
            scale(520),
            scale(328),
            scale(17),
            Some(hwnd),
            None,
            Some(hinstance.into()),
            None,
        )?
    };

    let edit_blyrics_key = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            edit_hidden_style,
            scale(454),
            scale(118),
            scale(228),
            scale(18),
            Some(hwnd),
            None,
            Some(hinstance.into()),
            None,
        )?
    };

    for edit in [edit_client_id, edit_ignored, edit_blyrics_key] {
        unsafe {
            SendMessageW(
                edit,
                WM_SETFONT,
                Some(WPARAM(font_body.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }

    let client_text = if initial_config.client_id == "YOUR_DISCORD_CLIENT_ID" {
        ""
    } else {
        initial_config.client_id.as_str()
    };
    set_edit_text(edit_client_id, client_text);
    set_edit_text(edit_ignored, &initial_config.ignored_apps.join(", "));
    set_edit_text(
        edit_blyrics_key,
        initial_config.betterlyrics_api_key.trim(),
    );

    let autostart_enabled = autostart::is_enabled();
    let toggle_anim = [
        bool_f32(initial_config.auto_discord_catalog),
        bool_f32(initial_config.detect_all_apps),
        bool_f32(initial_config.show_creative_ram),
        bool_f32(initial_config.show_cover),
        bool_f32(initial_config.show_timestamps),
        bool_f32(initial_config.fallback_to_other_sessions),
        bool_f32(autostart_enabled),
        bool_f32(initial_config.start_minimized),
        bool_f32(initial_config.lyrics_word_sync),
        bool_f32(initial_config.lyrics_frameless),
        bool_f32(initial_config.lyrics_topmost),
    ];

    let data = Box::new(WindowData {
        config_path,
        tx,
        status,
        screen_target,
        lyrics_hwnd,
        dpi,
        style,
        drawer_open: false,
        lang: initial_config.language,
        username: read_windows_username(initial_config.language),
        open_anim_start: None,
        welcome_start: None,
        base_win_y: init_y,
        layered_active: !initial_config.start_minimized,
        anim_timer_running: false,
        toggle_anim,
        edit_client_id,
        edit_ignored,
        edit_blyrics_key,
        priority_mode: initial_config.priority_mode,
        status_display_mode: initial_config.status_display_mode,
        auto_discord_catalog: initial_config.auto_discord_catalog,
        detect_all_apps: initial_config.detect_all_apps,
        show_creative_ram: initial_config.show_creative_ram,
        show_cover: initial_config.show_cover,
        show_timestamps: initial_config.show_timestamps,
        fallback_to_other_sessions: initial_config.fallback_to_other_sessions,
        autostart: autostart_enabled,
        start_minimized: initial_config.start_minimized,
        preserved_app_client_ids: initial_config.app_client_ids.clone(),
        lyrics_preset: initial_config.lyrics_preset,
        lyrics_font_size: initial_config.lyrics_font_size.clamp(16, 60),
        lyrics_align: initial_config.lyrics_align,
        lyrics_word_sync: initial_config.lyrics_word_sync,
        lyrics_frameless: initial_config.lyrics_frameless,
        lyrics_topmost: initial_config.lyrics_topmost,
        lyrics_dim: initial_config.lyrics_dim,
        lyrics_offset_ms: initial_config.lyrics_offset_ms,
        hover: HitZone::None,
        just_saved: false,
        bg_brush,
        card_brush,
        font_title,
        font_body,
        font_small,
    });

    let raw_ptr = Box::into_raw(data);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
    }

    if !initial_config.start_minimized {
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        unsafe {
            (&mut *raw_ptr).begin_open_animation(hwnd, true);
        }
    }

    Ok(WindowHandle(hwnd.0 as isize))
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowData;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let data = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            unsafe {
                SetTextColor(hdc, COL_WHITE);
                SetBkColor(hdc, COL_CARD_INNER);
            }
            LRESULT(data.card_brush.0 as isize)
        }

        WM_APP_STATUS => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_APP_SHOW => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
            data.begin_open_animation(hwnd, true);
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let (x, y) = lparam_xy(lparam);
            let zone = data.hit_test(x, y);
            if zone != data.hover {
                data.hover = zone;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let (x, y) = lparam_xy(lparam);
            match data.hit_test(x, y) {
                HitZone::SideLyricsOpen | HitZone::DrawerOpenMini => {
                    data.save_and_notify_lyrics(false);
                    data.lyrics_hwnd.open_mini();
                    return LRESULT(0);
                }
                HitZone::SideLyricsFull | HitZone::DrawerOpenFull => {
                    data.save_and_notify_lyrics(false);
                    data.lyrics_hwnd.open_fullscreen();
                    return LRESULT(0);
                }
                HitZone::SideLyricsGear => {
                    toggle_drawer(hwnd, data);
                    return LRESULT(0);
                }
                HitZone::DrawerPreset => {
                    data.lyrics_preset = data.lyrics_preset.next();
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerWordSync => {
                    data.lyrics_word_sync = !data.lyrics_word_sync;
                    data.save_and_notify_lyrics(false);
                    data.start_anim_timer(hwnd);
                }
                HitZone::DrawerFrameless => {
                    data.lyrics_frameless = !data.lyrics_frameless;
                    data.save_and_notify_lyrics(false);
                    data.start_anim_timer(hwnd);
                }
                HitZone::DrawerTopmost => {
                    data.lyrics_topmost = !data.lyrics_topmost;
                    data.save_and_notify_lyrics(false);
                    data.start_anim_timer(hwnd);
                }
                HitZone::DrawerAlign => {
                    data.lyrics_align = data.lyrics_align.toggle();
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerDim => {
                    data.lyrics_dim = data.lyrics_dim.next();
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerFontMinus => {
                    data.lyrics_font_size = (data.lyrics_font_size - 2).max(16);
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerFontPlus => {
                    data.lyrics_font_size = (data.lyrics_font_size + 2).min(60);
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerOffsetMinus => {
                    data.lyrics_offset_ms = (data.lyrics_offset_ms - 100).clamp(-5000, 5000);
                    data.save_and_notify_lyrics(false);
                }
                HitZone::DrawerOffsetPlus => {
                    data.lyrics_offset_ms = (data.lyrics_offset_ms + 100).clamp(-5000, 5000);
                    data.save_and_notify_lyrics(false);
                }
                HitZone::BtnScreenPicker => {
                    open_window_picker(hwnd, data);
                }
                HitZone::RowLanguage => {
                    data.lang = data.lang.toggle();
                    data.save_and_notify_lyrics(false);
                    let _ = data.tx.send(WorkerMsg::RefreshNow);
                }
                HitZone::RowPriority => data.priority_mode = data.priority_mode.next(),
                HitZone::RowStatusDisplay => {
                    data.status_display_mode = data.status_display_mode.next()
                }
                HitZone::ToggleCatalog => {
                    data.auto_discord_catalog = !data.auto_discord_catalog;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleDetectAll => {
                    data.detect_all_apps = !data.detect_all_apps;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleCreativeRam => {
                    data.show_creative_ram = !data.show_creative_ram;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleCover => {
                    data.show_cover = !data.show_cover;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleTime => {
                    data.show_timestamps = !data.show_timestamps;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleFallback => {
                    data.fallback_to_other_sessions = !data.fallback_to_other_sessions;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleAutostart => {
                    data.autostart = !data.autostart;
                    data.start_anim_timer(hwnd);
                }
                HitZone::ToggleStartMin => {
                    data.start_minimized = !data.start_minimized;
                    data.start_anim_timer(hwnd);
                }
                HitZone::BtnSave => {
                    data.save_and_notify_lyrics(true);
                    data.just_saved = true;
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_SAVED_ID, 1800, None);
                    }
                }
                HitZone::BtnTray => {
                    hide_to_tray(hwnd, data);
                    return LRESULT(0);
                }
                HitZone::None => return LRESULT(0),
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == TIMER_SAVED_ID {
                data.just_saved = false;
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_SAVED_ID);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if wparam.0 == TIMER_ANIM_ID {
                tick_animations(hwnd, data);
            }
            LRESULT(0)
        }

        WM_CLOSE => {
            hide_to_tray(hwnd, data);
            LRESULT(0)
        }

        WM_PAINT => {
            paint_window(hwnd, data);
            LRESULT(0)
        }

        WM_DESTROY => {
            let boxed = unsafe { Box::from_raw(ptr) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if boxed.anim_timer_running {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
                }
                let _ = DeleteObject(boxed.bg_brush.into());
                let _ = DeleteObject(boxed.card_brush.into());
                let _ = DeleteObject(boxed.font_title.into());
                let _ = DeleteObject(boxed.font_body.into());
                let _ = DeleteObject(boxed.font_small.into());
            }
            LRESULT(0)
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn hide_to_tray(hwnd: HWND, data: &mut WindowData) {
    if data.anim_timer_running {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        }
        data.anim_timer_running = false;
    }
    data.open_anim_start = None;
    data.welcome_start = None;
    if data.layered_active {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
        }
        data.layered_active = false;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn tick_animations(hwnd: HWND, data: &mut WindowData) {
    let mut keep_running = false;

    if let Some(start) = data.open_anim_start {
        let t = (start.elapsed().as_secs_f32() / 0.26).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        let alpha = (ease * 255.0).round() as u8;
        let offset_y = ((1.0 - ease) * data.s(14) as f32).round() as i32;

        let mut r = RECT::default();
        if unsafe { GetWindowRect(hwnd, &raw mut r) }.is_ok() {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    data.base_win_y + offset_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        if data.layered_active {
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
            }
        }

        if t >= 1.0 {
            data.open_anim_start = None;
            if data.layered_active {
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
                data.layered_active = false;
            }
        } else {
            keep_running = true;
        }
    }

    if let Some(w_start) = data.welcome_start {
        if w_start.elapsed().as_secs_f32() >= 2.8 {
            data.welcome_start = None;
        } else {
            keep_running = true;
        }
    }

    let targets = data.toggle_targets();
    for (anim, &target) in data.toggle_anim.iter_mut().zip(targets.iter()) {
        let tgt = bool_f32(target);
        let diff = tgt - *anim;
        if diff.abs() < 0.015 {
            *anim = tgt;
        } else {
            *anim += diff * 0.28;
            keep_running = true;
        }
    }

    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }

    if !keep_running && data.anim_timer_running {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        }
        data.anim_timer_running = false;
    }
}

fn toggle_drawer(hwnd: HWND, data: &mut WindowData) {
    data.drawer_open = !data.drawer_open;
    let client_w_px = if data.drawer_open { 708 } else { 428 };
    let client_w = data.s(client_w_px);
    let client_h = data.s(606);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, data.style, false, WINDOW_EX_STYLE(0), data.dpi);
        let _ = ShowWindow(
            data.edit_blyrics_key,
            if data.drawer_open { SW_SHOW } else { SW_HIDE },
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOMOVE | SWP_NOZORDER,
        );
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn open_window_picker(hwnd: HWND, data: &WindowData) {
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    let lang = data.lang;
    append_menu_item(
        hmenu,
        1,
        pick(lang, "Выкл (авто-обложки / иконка)", "Off (auto covers / icon)"),
    );
    append_menu_item(
        hmenu,
        2,
        pick(lang, "Активное окно (экран сейчас)", "Active window (current screen)"),
    );
    unsafe {
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    }

    let windows = creative::list_capturable_windows(hwnd);
    for (idx, w) in windows.iter().enumerate() {
        let mut short_title = w.title.clone();
        if short_title.chars().count() > 48 {
            short_title = short_title.chars().take(47).collect::<String>() + "…";
        }
        let label = format!("[{}] {}", w.exe_name, short_title);
        append_menu_item(hmenu, 100 + idx, &label);
    }

    let btn = data.rect_screen_btn();
    let mut pt = POINT {
        x: btn.left,
        y: btn.bottom,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &raw mut pt);
        let _ = SetForegroundWindow(hwnd);
    }

    let chosen = unsafe {
        TrackPopupMenuEx(
            hmenu,
            (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
    };
    unsafe {
        let _ = DestroyMenu(hmenu);
    }

    let cmd = chosen.0 as usize;
    if cmd == 0 {
        return;
    }

    let new_target = if cmd == 1 {
        ScreenshotTarget::Off
    } else if cmd == 2 {
        ScreenshotTarget::Foreground
    } else if let Some(w) = windows.get(cmd.saturating_sub(100)) {
        ScreenshotTarget::Window {
            hwnd: w.hwnd,
            exe_name: w.exe_name.clone(),
            title: w.title.clone(),
        }
    } else {
        return;
    };

    if let Ok(mut guard) = data.screen_target.lock() {
        *guard = new_target;
    }
    let _ = data.tx.send(WorkerMsg::RefreshNow);
}

fn append_menu_item(hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU, id: usize, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = AppendMenuW(hmenu, MF_STRING, id, PCWSTR(wide.as_ptr()));
    }
}

fn paint_window(hwnd: HWND, data: &WindowData) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &raw mut client);
    }
    let w = client.right - client.left;
    let h = client.bottom - client.top;

    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let mem_bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
    let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };

    unsafe {
        FillRect(mem_dc, &client, data.bg_brush);
        SetBkMode(mem_dc, TRANSPARENT);
    }

    let lang = data.lang;
    let status_snap = data.status.lock().map(|s| s.clone()).unwrap_or_default();
    let screen_label = data
        .screen_target
        .lock()
        .map(|t| t.button_label(lang))
        .unwrap_or_else(|_| pick(lang, "Выкл", "Off").to_string());

    let card = data.rect_status_card();
    draw_round_box(mem_dc, &card, data.s(10), COL_CARD, COL_BORDER);

    let welcome_elapsed = data.welcome_start.map(|s| s.elapsed().as_secs_f32());
    if let Some(sec) = welcome_elapsed
        && sec < 2.8
    {
        let bar_r = RECT {
            left: card.left + data.s(6),
            top: card.top + data.s(12),
            right: card.left + data.s(9),
            bottom: card.bottom - data.s(12),
        };
        draw_round_box(mem_dc, &bar_r, data.s(2), COL_WHITE, COL_WHITE);

        let greet = match lang {
            Lang::Ru => format!("✦  Привет, {}!", data.username),
            Lang::En => format!("✦  Hello, {}!", data.username),
        };
        let r1 = RECT {
            left: card.left + data.s(18),
            top: card.top + data.s(12),
            right: card.right - data.s(14),
            bottom: card.top + data.s(36),
        };
        draw_text_line(mem_dc, data.font_title, COL_WHITE, &r1, &greet, false);

        let sub = if status_snap.secondary_line.is_empty() {
            pick(lang, "SMTC готов к работе", "SMTC is ready").to_string()
        } else {
            format!(
                "{} {}",
                pick(lang, "Сейчас:", "Now:"),
                status_snap.primary_line
            )
        };
        let r2 = RECT {
            left: card.left + data.s(18),
            top: card.top + data.s(38),
            right: card.right - data.s(14),
            bottom: card.top + data.s(58),
        };
        draw_text_line(mem_dc, data.font_body, COL_MUTED, &r2, &sub, false);

        let t = (sec / 2.8).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        let track_l = card.left + data.s(18);
        let track_r = card.right - data.s(16);
        let track_y = card.bottom - data.s(12);
        let fill_w = ((track_r - track_l) as f32 * ease) as i32;
        let bg_bar = RECT {
            left: track_l,
            top: track_y,
            right: track_r,
            bottom: track_y + data.s(3),
        };
        draw_round_box(mem_dc, &bg_bar, data.s(2), COL_DIVIDER, COL_DIVIDER);
        if fill_w > data.s(3) {
            let fg_bar = RECT {
                left: track_l,
                top: track_y,
                right: track_l + fill_w,
                bottom: track_y + data.s(3),
            };
            draw_round_box(mem_dc, &fg_bar, data.s(2), COL_WHITE, COL_WHITE);
        }
    } else {
        let (accent_col, rpc_label) = match &status_snap.rpc {
            RpcConnState::MissingClientId => (
                COL_AMBER,
                pick(
                    lang,
                    "Укажите базовый Client ID ниже",
                    "Enter base Client ID below",
                )
                .to_string(),
            ),
            RpcConnState::WaitingDiscord => (
                COL_AMBER,
                pick(lang, "Ожидание Discord...", "Waiting for Discord...").to_string(),
            ),
            RpcConnState::ConnectedMusic => (
                COL_GREEN,
                pick(lang, "Подключено · Музыка", "Connected · Music").to_string(),
            ),
            RpcConnState::ConnectedApp(app) => (
                COL_WHITE,
                format!("{} · {app}", pick(lang, "Подключено", "Connected")),
            ),
            RpcConnState::Error(err) => {
                (COL_RED, format!("{}: {err}", pick(lang, "Ошибка", "Error")))
            }
        };

        let bar_r = RECT {
            left: card.left + data.s(6),
            top: card.top + data.s(12),
            right: card.left + data.s(9),
            bottom: card.bottom - data.s(12),
        };
        draw_round_box(mem_dc, &bar_r, data.s(2), accent_col, accent_col);

        draw_dot(
            mem_dc,
            card.left + data.s(18),
            card.top + data.s(18),
            data.s(7),
            accent_col,
        );

        let rpc_rect = RECT {
            left: card.left + data.s(31),
            top: card.top + data.s(11),
            right: card.right - data.s(12),
            bottom: card.top + data.s(31),
        };
        draw_text_line(mem_dc, data.font_title, COL_WHITE, &rpc_rect, &rpc_label, false);

        let primary_display = if status_snap.primary_line.is_empty() {
            pick(lang, "Пауза / ничего не играет", "Paused / nothing playing")
        } else {
            &status_snap.primary_line
        };
        let line1_rect = RECT {
            left: card.left + data.s(18),
            top: card.top + data.s(36),
            right: card.right - data.s(12),
            bottom: card.top + data.s(56),
        };
        let line1_col = if status_snap.secondary_line.is_empty() {
            COL_MUTED
        } else {
            COL_WHITE
        };
        draw_text_line(
            mem_dc,
            data.font_body,
            line1_col,
            &line1_rect,
            primary_display,
            false,
        );

        let line2_rect = RECT {
            left: card.left + data.s(18),
            top: card.top + data.s(58),
            right: card.right - data.s(12),
            bottom: card.top + data.s(76),
        };
        let line2_text = if status_snap.secondary_line.is_empty() {
            pick(
                lang,
                "Ожидание плеера или активного окна",
                "Waiting for media player or active window",
            )
        } else {
            &status_snap.secondary_line
        };
        draw_text_line(mem_dc, data.font_small, COL_MUTED, &line2_rect, line2_text, false);
    }

    let id_card = data.rect_id_card();
    draw_round_box(mem_dc, &id_card, data.s(10), COL_CARD, COL_BORDER);

    let lbl_cid = RECT { left: data.s(26), top: data.s(111), right: data.s(354), bottom: data.s(127) };
    draw_text_line(
        mem_dc,
        data.font_small,
        COL_MUTED,
        &lbl_cid,
        pick(lang, "DISCORD CLIENT ID (БАЗОВЫЙ)", "DISCORD CLIENT ID (BASE)"),
        false,
    );
    draw_round_box(mem_dc, &data.rect_client_box(), data.s(6), COL_CARD_INNER, COL_BORDER);

    let lbl_scr = RECT { left: data.s(26), top: data.s(158), right: data.s(354), bottom: data.s(173) };
    draw_text_line(
        mem_dc,
        data.font_small,
        COL_MUTED,
        &lbl_scr,
        pick(
            lang,
            "СКРИН ОКНА (ВМЕСТО ОБЛОЖКИ / ЛОГО)",
            "WINDOW CAPTURE (INSTEAD OF COVER / ICON)",
        ),
        false,
    );
    let scr_rect = data.rect_screen_btn();
    let scr_bg = if data.hover == HitZone::BtnScreenPicker {
        COL_BTN_HOV
    } else {
        COL_CARD_INNER
    };
    draw_round_box(mem_dc, &scr_rect, data.s(6), scr_bg, COL_BORDER);
    let scr_text_r = RECT {
        left: scr_rect.left + data.s(10),
        top: scr_rect.top,
        right: scr_rect.right - data.s(24),
        bottom: scr_rect.bottom,
    };
    draw_text_line(mem_dc, data.font_body, COL_WHITE, &scr_text_r, &screen_label, false);
    let arrow_r = RECT {
        left: scr_rect.right - data.s(22),
        top: scr_rect.top,
        right: scr_rect.right - data.s(6),
        bottom: scr_rect.bottom,
    };
    draw_text_line(mem_dc, data.font_small, COL_MUTED, &arrow_r, "▾", true);

    let set_card = data.rect_settings_card();
    draw_round_box(mem_dc, &set_card, data.s(10), COL_CARD, COL_BORDER);

    draw_value_row(mem_dc, data, &data.rect_row_language(), "Язык / Language", lang.label(), data.hover == HitZone::RowLanguage);
    draw_value_row(mem_dc, data, &data.rect_row_priority(), pick(lang, "Приоритет", "Priority"), data.priority_mode.label(lang), data.hover == HitZone::RowPriority);
    draw_value_row(mem_dc, data, &data.rect_row_status_disp(), pick(lang, "Имя в списке", "List status"), data.status_display_mode.label(lang), data.hover == HitZone::RowStatusDisplay);
    draw_hairline(mem_dc, data.s(26), data.s(294), data.s(354));

    draw_toggle_row(mem_dc, data, &data.rect_toggle_catalog(), pick(lang, "База иконок и имён Discord", "Discord icons & names DB"), data.toggle_anim[0], data.hover == HitZone::ToggleCatalog);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_detect_all(), pick(lang, "Отслеживать любые окна", "Detect any active window"), data.toggle_anim[1], data.hover == HitZone::ToggleDetectAll);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_creative_ram(), pick(lang, "Показывать ОЗУ программ", "Show app RAM usage"), data.toggle_anim[2], data.hover == HitZone::ToggleCreativeRam);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_cover(), pick(lang, "Обложки (iTunes / Deezer / SMTC)", "Covers (iTunes / Deezer / SMTC)"), data.toggle_anim[3], data.hover == HitZone::ToggleCover);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_time(), pick(lang, "Показывать время трека", "Show track timestamps"), data.toggle_anim[4], data.hover == HitZone::ToggleTime);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_fallback(), pick(lang, "Не перебивать музыку браузером", "Keep music if browser ignored"), data.toggle_anim[5], data.hover == HitZone::ToggleFallback);
    draw_hairline(mem_dc, data.s(26), data.s(437), data.s(354));

    draw_toggle_row(mem_dc, data, &data.rect_toggle_autostart(), pick(lang, "Запускать вместе с Windows", "Start with Windows"), data.toggle_anim[6], data.hover == HitZone::ToggleAutostart);
    draw_toggle_row(mem_dc, data, &data.rect_toggle_start_min(), pick(lang, "Запускать свёрнутым в трей", "Start minimized to tray"), data.toggle_anim[7], data.hover == HitZone::ToggleStartMin);

    let lbl_ign = RECT { left: data.s(16), top: data.s(498), right: data.s(364), bottom: data.s(513) };
    draw_text_line(
        mem_dc,
        data.font_small,
        COL_MUTED,
        &lbl_ign,
        pick(lang, "ИГНОРИРОВАТЬ (ЧЕРЕЗ ЗАПЯТУЮ)", "IGNORE APPS (COMMA-SEPARATED)"),
        false,
    );
    draw_round_box(mem_dc, &data.rect_ignored_box(), data.s(7), COL_CARD_INNER, COL_BORDER);

    let (save_bg, save_fg) = if data.just_saved {
        (COL_GREEN, COL_WHITE)
    } else if data.hover == HitZone::BtnSave {
        (COL_WHITE_HOV, COL_BLACK)
    } else {
        (COL_WHITE, COL_BLACK)
    };
    let save_rect = data.rect_btn_save();
    draw_round_box(mem_dc, &save_rect, data.s(8), save_bg, save_bg);
    let save_label = if data.just_saved {
        pick(lang, "Сохранено ✓", "Saved ✓")
    } else {
        pick(lang, "Сохранить и применить", "Save & Apply")
    };
    draw_text_line(mem_dc, data.font_title, save_fg, &save_rect, save_label, true);

    let (tray_bg, tray_fg) = if data.hover == HitZone::BtnTray {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN_SEC, COL_WHITE)
    };
    let tray_rect = data.rect_btn_tray();
    draw_round_box(mem_dc, &tray_rect, data.s(8), tray_bg, COL_BORDER);
    draw_text_line(mem_dc, data.font_body, tray_fg, &tray_rect, pick(lang, "В трей", "To Tray"), true);

    // Правая полоса текста песен
    let side_bg = RECT { left: data.s(380), top: 0, right: data.s(428), bottom: h };
    let side_brush = unsafe { CreateSolidBrush(COL_SIDE) };
    unsafe {
        FillRect(mem_dc, &side_bg, side_brush);
        let _ = DeleteObject(side_brush.into());
    }
    let div_r = RECT { left: data.s(380), top: 0, right: data.s(381), bottom: h };
    let div_brush = unsafe { CreateSolidBrush(COL_BORDER) };
    unsafe {
        FillRect(mem_dc, &div_r, div_brush);
        let _ = DeleteObject(div_brush.into());
    }

    let r_open = data.rect_side_lyrics_open();
    let open_bg = if data.hover == HitZone::SideLyricsOpen {
        COL_WHITE_HOV
    } else {
        COL_WHITE
    };
    draw_round_box(mem_dc, &r_open, data.s(8), open_bg, open_bg);
    let note_r = RECT { left: r_open.left, top: r_open.top + data.s(10), right: r_open.right, bottom: r_open.top + data.s(34) };
    draw_text_line(mem_dc, data.font_title, COL_BLACK, &note_r, "♪", true);
    let vertical_letters: &[&str] = match lang {
        Lang::Ru => &["Т", "Е", "К", "С", "Т"],
        Lang::En => &["L", "Y", "R", "I", "C", "S"],
    };
    let step = if vertical_letters.len() > 5 { 11 } else { 13 };
    for (idx, ch) in vertical_letters.iter().enumerate() {
        let cr = RECT {
            left: r_open.left,
            top: r_open.top + data.s(34 + idx as i32 * step),
            right: r_open.right,
            bottom: r_open.top + data.s(47 + idx as i32 * step),
        };
        draw_text_line(mem_dc, data.font_small, COL_BLACK, &cr, ch, true);
    }

    let r_full = data.rect_side_lyrics_full();
    let (full_bg, full_fg) = if data.hover == HitZone::SideLyricsFull {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN_SEC, COL_WHITE)
    };
    draw_round_box(mem_dc, &r_full, data.s(8), full_bg, COL_BORDER);
    draw_text_line(mem_dc, data.font_title, full_fg, &r_full, "⛶", true);

    let r_gear = data.rect_side_lyrics_gear();
    let (gear_bg, gear_fg) = if data.drawer_open || data.hover == HitZone::SideLyricsGear {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN_SEC, COL_WHITE)
    };
    draw_round_box(mem_dc, &r_gear, data.s(8), gear_bg, COL_BORDER);
    draw_text_line(mem_dc, data.font_title, gear_fg, &r_gear, "⚙", true);

    if data.drawer_open {
        let div2 = RECT { left: data.s(428), top: 0, right: data.s(429), bottom: h };
        let div2_b = unsafe { CreateSolidBrush(COL_BORDER) };
        unsafe {
            FillRect(mem_dc, &div2, div2_b);
            let _ = DeleteObject(div2_b.into());
        }

        let d_title = RECT { left: data.s(444), top: data.s(14), right: data.s(692), bottom: data.s(34) };
        draw_text_line(mem_dc, data.font_title, COL_WHITE, &d_title, pick(lang, "Настройки текста песен", "Lyrics Settings"), false);

        let lbl_src = RECT { left: data.s(444), top: data.s(38), right: data.s(692), bottom: data.s(54) };
        draw_text_line(mem_dc, data.font_small, COL_MUTED, &lbl_src, pick(lang, "ПРИОРИТЕТ ИСТОЧНИКОВ", "SOURCE PRIORITY"), false);
        let r_preset = data.rect_drawer_preset();
        let p_bg = if data.hover == HitZone::DrawerPreset { COL_BTN_HOV } else { COL_CARD_INNER };
        draw_round_box(mem_dc, &r_preset, data.s(7), p_bg, COL_BORDER);
        let p_txt = RECT { left: r_preset.left + data.s(10), top: r_preset.top, right: r_preset.right - data.s(10), bottom: r_preset.bottom };
        draw_text_line(mem_dc, data.font_body, COL_WHITE, &p_txt, data.lyrics_preset.label(lang), false);

        let lbl_key = RECT { left: data.s(444), top: data.s(94), right: data.s(692), bottom: data.s(110) };
        draw_text_line(mem_dc, data.font_small, COL_MUTED, &lbl_key, pick(lang, "BETTER LYRICS API KEY (ОПЦИОНАЛЬНО)", "BETTER LYRICS API KEY (OPTIONAL)"), false);
        draw_round_box(mem_dc, &data.rect_drawer_key_box(), data.s(7), COL_CARD_INNER, COL_BORDER);

        draw_toggle_row(mem_dc, data, &data.rect_drawer_word_sync(), pick(lang, "Бегущее караоке (Spicy / TTML)", "Word karaoke wipe (Spicy / TTML)"), data.toggle_anim[8], data.hover == HitZone::DrawerWordSync);
        draw_toggle_row(mem_dc, data, &data.rect_drawer_frameless(), pick(lang, "Мини-окно без рамки", "Frameless mini window"), data.toggle_anim[9], data.hover == HitZone::DrawerFrameless);
        draw_toggle_row(mem_dc, data, &data.rect_drawer_topmost(), pick(lang, "Поверх всех окон", "Always on top"), data.toggle_anim[10], data.hover == HitZone::DrawerTopmost);

        draw_value_row(mem_dc, data, &data.rect_drawer_align(), pick(lang, "Выравнивание", "Alignment"), data.lyrics_align.label(lang), data.hover == HitZone::DrawerAlign);
        draw_value_row(mem_dc, data, &data.rect_drawer_dim(), pick(lang, "Затемнение строк", "Inactive line dim"), data.lyrics_dim.label(lang), data.hover == HitZone::DrawerDim);

        let font_lbl = RECT { left: data.s(444), top: data.s(310), right: data.s(610), bottom: data.s(336) };
        let font_txt = format!("{}: {} px", pick(lang, "Шрифт", "Font"), data.lyrics_font_size);
        draw_text_line(mem_dc, data.font_body, COL_WHITE, &font_lbl, &font_txt, false);
        draw_step_btn(mem_dc, data, &data.rect_drawer_font_minus(), "−", data.hover == HitZone::DrawerFontMinus);
        draw_step_btn(mem_dc, data, &data.rect_drawer_font_plus(), "+", data.hover == HitZone::DrawerFontPlus);

        let off_lbl = RECT { left: data.s(444), top: data.s(346), right: data.s(610), bottom: data.s(372) };
        let off_sec = data.lyrics_offset_ms as f64 / 1000.0;
        let off_txt = format!(
            "{}: {off_sec:+.1} {}",
            pick(lang, "Сдвиг", "Offset"),
            pick(lang, "с", "s")
        );
        draw_text_line(mem_dc, data.font_body, COL_WHITE, &off_lbl, &off_txt, false);
        draw_step_btn(mem_dc, data, &data.rect_drawer_off_minus(), "−", data.hover == HitZone::DrawerOffsetMinus);
        draw_step_btn(mem_dc, data, &data.rect_drawer_off_plus(), "+", data.hover == HitZone::DrawerOffsetPlus);

        let hint1 = RECT { left: data.s(444), top: data.s(394), right: data.s(692), bottom: data.s(414) };
        draw_text_line(mem_dc, data.font_small, COL_MUTED, &hint1, pick(lang, "F11 / двойной клик — Полный экран", "F11 / double-click — Fullscreen"), false);
        let hint2 = RECT { left: data.s(444), top: data.s(414), right: data.s(692), bottom: data.s(434) };
        draw_text_line(mem_dc, data.font_small, COL_MUTED, &hint2, pick(lang, "Esc — Выход / Закрыть окно текста", "Esc — Exit / Close lyrics window"), false);

        let r_dm = data.rect_drawer_open_mini();
        let (dm_bg, dm_fg) = if data.hover == HitZone::DrawerOpenMini {
            (COL_WHITE, COL_BLACK)
        } else {
            (COL_BTN_SEC, COL_WHITE)
        };
        draw_round_box(mem_dc, &r_dm, data.s(8), dm_bg, COL_BORDER);
        draw_text_line(mem_dc, data.font_body, dm_fg, &r_dm, pick(lang, "Окно текста", "Lyrics window"), true);

        let r_df = data.rect_drawer_open_full();
        let df_bg = if data.hover == HitZone::DrawerOpenFull { COL_WHITE_HOV } else { COL_WHITE };
        draw_round_box(mem_dc, &r_df, data.s(8), df_bg, df_bg);
        draw_text_line(mem_dc, data.font_title, COL_BLACK, &r_df, pick(lang, "На весь экран", "Fullscreen"), true);
    }

    unsafe {
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn draw_hairline(hdc: HDC, left: i32, y: i32, right: i32) {
    let r = RECT { left, top: y, right, bottom: y + 1 };
    let b = unsafe { CreateSolidBrush(COL_DIVIDER) };
    unsafe {
        FillRect(hdc, &r, b);
        let _ = DeleteObject(b.into());
    }
}

fn draw_value_row(
    hdc: HDC,
    data: &WindowData,
    r: &RECT,
    label: &str,
    value: &str,
    hovered: bool,
) {
    let text_col = if hovered { COL_WHITE } else { COLORREF(0x00DE_DCDF) };
    let left_r = RECT { left: r.left, top: r.top, right: r.left + data.s(134), bottom: r.bottom };
    let right_r = RECT { left: r.left + data.s(136), top: r.top, right: r.right, bottom: r.bottom };
    draw_text_line(hdc, data.font_body, text_col, &left_r, label, false);

    let mut wide: Vec<u16> = value.encode_utf16().collect();
    let mut rr = right_r;
    unsafe {
        let old_f = SelectObject(hdc, data.font_small.into());
        SetTextColor(hdc, COL_WHITE);
        DrawTextW(hdc, &mut wide, &mut rr, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, old_f);
    }
}

fn draw_step_btn(hdc: HDC, data: &WindowData, r: &RECT, label: &str, hovered: bool) {
    let (bg, fg) = if hovered {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN_SEC, COL_WHITE)
    };
    draw_round_box(hdc, r, data.s(6), bg, COL_BORDER);
    draw_text_line(hdc, data.font_title, fg, r, label, true);
}

fn draw_round_box(hdc: HDC, r: &RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

fn draw_dot(hdc: HDC, x: i32, y: i32, size: i32, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = Ellipse(hdc, x, y, x + size, y + size);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

fn draw_toggle_row(
    hdc: HDC,
    data: &WindowData,
    r: &RECT,
    label: &str,
    anim: f32,
    hovered: bool,
) {
    let text_col = if hovered { COL_WHITE } else { COLORREF(0x00DE_DCDF) };
    let text_r = RECT {
        left: r.left,
        top: r.top,
        right: r.right - data.s(44),
        bottom: r.bottom,
    };
    draw_text_line(hdc, data.font_body, text_col, &text_r, label, false);

    let sw_w = data.s(34);
    let sw_h = data.s(18);
    let sw_x = r.right - sw_w;
    let sw_y = r.top + ((r.bottom - r.top) - sw_h) / 2;
    let sw_r = RECT {
        left: sw_x,
        top: sw_y,
        right: sw_x + sw_w,
        bottom: sw_y + sw_h,
    };

    let t = anim.clamp(0.0, 1.0);
    let pill_col = lerp_color(COL_PILL_OFF, COL_WHITE, t);
    draw_round_box(hdc, &sw_r, sw_h, pill_col, pill_col);

    let knob_sz = sw_h - data.s(6);
    let knob_y = sw_y + data.s(3);
    let min_x = sw_r.left + data.s(3);
    let max_x = sw_r.right - knob_sz - data.s(3);
    let knob_x = min_x + ((max_x - min_x) as f32 * t).round() as i32;
    let knob_col = lerp_color(COL_WHITE, COL_BLACK, t);
    draw_dot(hdc, knob_x, knob_y, knob_sz, knob_col);
}

fn draw_text_line(
    hdc: HDC,
    font: HFONT,
    color: COLORREF,
    rect: &RECT,
    text: &str,
    centered: bool,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    let mut r = *rect;
    let flags = if centered {
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS
    } else {
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS
    };
    unsafe {
        let old_font = SelectObject(hdc, font.into());
        SetTextColor(hdc, color);
        DrawTextW(hdc, &mut wide, &mut r, flags);
        SelectObject(hdc, old_font);
    }
}

unsafe fn make_font(px: i32, weight: i32) -> HFONT {
    let mut lf = LOGFONTW {
        lfHeight: -px,
        lfWeight: weight,
        lfCharSet: DEFAULT_CHARSET,
        lfOutPrecision: OUT_DEFAULT_PRECIS,
        lfClipPrecision: CLIP_DEFAULT_PRECIS,
        lfQuality: CLEARTYPE_QUALITY,
        lfPitchAndFamily: (FF_DONTCARE.0 | DEFAULT_PITCH.0) as u8,
        ..Default::default()
    };
    let face: Vec<u16> = "Segoe UI".encode_utf16().chain(std::iter::once(0)).collect();
    let n = face.len().min(lf.lfFaceName.len());
    lf.lfFaceName[..n].copy_from_slice(&face[..n]);
    unsafe { CreateFontIndirectW(&lf) }
}

fn read_windows_username(lang: Lang) -> String {
    let raw = std::env::var("USERNAME").unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return pick(lang, "друг", "friend").to_string();
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().to_string() + chars.as_str(),
        None => pick(lang, "друг", "friend").to_string(),
    }
}

fn lerp_color(c1: COLORREF, c2: COLORREF, t: f32) -> COLORREF {
    let r1 = (c1.0 & 0xFF) as f32;
    let g1 = ((c1.0 >> 8) & 0xFF) as f32;
    let b1 = ((c1.0 >> 16) & 0xFF) as f32;

    let r2 = (c2.0 & 0xFF) as f32;
    let g2 = ((c2.0 >> 8) & 0xFF) as f32;
    let b2 = ((c2.0 >> 16) & 0xFF) as f32;

    let r = (r1 + (r2 - r1) * t).round() as u32;
    let g = (g1 + (g2 - g1) * t).round() as u32;
    let b = (b1 + (b2 - b1) * t).round() as u32;

    COLORREF(r | (g << 8) | (b << 16))
}

fn bool_f32(v: bool) -> f32 {
    if v { 1.0 } else { 0.0 }
}

fn set_edit_text(hwnd: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, windows::core::PCWSTR(wide.as_ptr()));
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn pt_in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn lparam_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}