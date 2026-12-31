use crate::config::{LyricsAlign, LyricsDimLevel};
use crate::i18n::{Lang, pick};
use crate::lyrics::{LyricLine, LyricWord, LyricsData};
use crate::smtc;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontIndirectW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FF_DONTCARE, FillRect,
    GetMonitorInfoW, GetTextExtentPoint32W, HBRUSH, HDC, HFONT, IntersectClipRect, InvalidateRect,
    LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, PS_SOLID, RestoreDC, RoundRect, SRCCOPY, SaveDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWL_STYLE, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, GetWindowRect, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, KillTimer, LoadCursorW,
    LoadIconW, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCLBUTTONDBLCLK, WM_NCHITTEST, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WINDOW_EX_STYLE,
    WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

pub const WM_LYRICS_DATA: u32 = WM_APP + 10;
pub const WM_LYRICS_OPEN_MINI: u32 = WM_APP + 11;
pub const WM_LYRICS_OPEN_FULL: u32 = WM_APP + 12;
pub const WM_LYRICS_APPLY_SETTINGS: u32 = WM_APP + 13;

const TIMER_ANIM_ID: usize = 101;
const VK_ESCAPE_CODE: usize = 0x1B;
const VK_F11_CODE: usize = 0x7A;

const COL_BG: COLORREF = COLORREF(0x0000_0000);      // #000000
const COL_BAR: COLORREF = COLORREF(0x0007_0707);     // #070707
const COL_BTN: COLORREF = COLORREF(0x0014_1414);     // #141414
const COL_BORDER: COLORREF = COLORREF(0x002A_2626);  // #26262A
const COL_WHITE: COLORREF = COLORREF(0x00FF_FFFF);   // #FFFFFF
const COL_BLACK: COLORREF = COLORREF(0x0000_0000);   // #000000
const COL_MUTED: COLORREF = COLORREF(0x008A_8484);   // #84848A
const COL_UNLIT_WORD: COLORREF = COLORREF(0x0060_5A5A);

#[derive(Debug, Clone)]
pub struct LyricsVisualSettings {
    pub lang: Lang,
    pub font_size: i32,
    pub align: LyricsAlign,
    pub word_sync: bool,
    pub frameless: bool,
    pub topmost: bool,
    pub dim: LyricsDimLevel,
    pub offset_ms: i64,
}

#[derive(Debug, Clone)]
pub struct LyricsSharedState {
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    pub loading: bool,
    pub start_unix_ms: i64,
    pub duration_ms: i64,
    pub lyrics: Option<LyricsData>,
    pub settings: LyricsVisualSettings,
}

impl LyricsSharedState {
    pub fn new(settings: LyricsVisualSettings) -> Self {
        let idle_title = pick(settings.lang, "Нет активного трека", "No active track").to_string();
        Self {
            title: idle_title,
            artist: String::new(),
            is_playing: false,
            loading: false,
            start_unix_ms: 0,
            duration_ms: 0,
            lyrics: None,
            settings,
        }
    }

    pub fn current_song_pos_ms(&self) -> i64 {
        if !self.is_playing || self.start_unix_ms <= 0 {
            return -1;
        }
        let now = smtc::now_unix_ms();
        let raw = now - self.start_unix_ms + self.settings.offset_ms;
        if self.duration_ms > 0 {
            raw.clamp(0, self.duration_ms)
        } else {
            raw.max(0)
        }
    }
}

#[derive(Clone, Copy)]
pub struct LyricsWindowHandle(pub isize);

impl LyricsWindowHandle {
    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    pub fn notify_data(self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_LYRICS_DATA, WPARAM(0), LPARAM(0));
        }
    }

    pub fn open_mini(self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_LYRICS_OPEN_MINI, WPARAM(0), LPARAM(0));
        }
    }

    pub fn open_fullscreen(self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_LYRICS_OPEN_FULL, WPARAM(0), LPARAM(0));
        }
    }

    pub fn apply_settings(self) {
        unsafe {
            let _ = PostMessageW(
                Some(self.hwnd()),
                WM_LYRICS_APPLY_SETTINGS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn destroy(self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitBtn {
    None,
    ToggleFullscreen,
    Close,
}

struct LyricsWndData {
    shared: Arc<Mutex<LyricsSharedState>>,
    is_fullscreen: bool,
    opened_directly_fullscreen: bool,
    saved_mini_rect: RECT,
    frameless_applied: bool,
    topmost_applied: bool,
    scroll_y: f32,
    manual_scroll_until_ms: i64,
    hover: HitBtn,
    bg_brush: HBRUSH,
    font_header: HFONT,
    font_meta: HFONT,
    font_lyric: HFONT,
    font_lyric_active: HFONT,
    cached_font_px: i32,
    timer_running: bool,
}

impl LyricsWndData {
    fn rect_btn_full(&self, client_w: i32) -> RECT {
        RECT {
            left: client_w - 74,
            top: 10,
            right: client_w - 42,
            bottom: 36,
        }
    }

    fn rect_btn_close(&self, client_w: i32) -> RECT {
        RECT {
            left: client_w - 38,
            top: 10,
            right: client_w - 10,
            bottom: 36,
        }
    }

    fn rebuild_lyric_fonts(&mut self, px: i32) {
        if self.cached_font_px == px && !self.font_lyric.is_invalid() {
            return;
        }
        unsafe {
            if !self.font_lyric.is_invalid() {
                let _ = DeleteObject(self.font_lyric.into());
            }
            if !self.font_lyric_active.is_invalid() {
                let _ = DeleteObject(self.font_lyric_active.into());
            }
            self.font_lyric = make_font(px, 600);
            self.font_lyric_active = make_font(px + 2, 700);
        }
        self.cached_font_px = px;
    }

    fn update_timer(&mut self, hwnd: HWND, is_playing: bool) {
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let want = visible && is_playing;
        if want && !self.timer_running {
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ANIM_ID, 16, None);
            }
            self.timer_running = true;
        } else if !want && self.timer_running {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
            }
            self.timer_running = false;
        }
    }
}

pub fn create_lyrics_window(
    shared: Arc<Mutex<LyricsSharedState>>,
) -> windows::core::Result<LyricsWindowHandle> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let bg_brush = unsafe { CreateSolidBrush(COL_BG) };
    let app_icon = unsafe {
        LoadIconW(Some(hinstance.into()), PCWSTR(1usize as *const u16)).unwrap_or_default()
    };

    let class_name = w!("SmtcLyricsWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(lyrics_wnd_proc),
        hInstance: hinstance.into(),
        hIcon: app_icon,
        hIconSm: app_icon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hbrBackground: bg_brush,
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };

    let (init_frameless, init_topmost, init_font_px, init_lang) = shared
        .lock()
        .map(|s| {
            (
                s.settings.frameless,
                s.settings.topmost,
                s.settings.font_size,
                s.settings.lang,
            )
        })
        .unwrap_or((false, false, 28, Lang::En));

    let style = if init_frameless {
        WS_POPUP | WS_THICKFRAME
    } else {
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME
    };

    let win_title = match init_lang {
        Lang::Ru => w!("SMTC · Текст"),
        Lang::En => w!("SMTC · Lyrics"),
    };

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            win_title,
            style,
            560,
            120,
            480,
            380,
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

    let font_header = unsafe { make_font(14, 600) };
    let font_meta = unsafe { make_font(12, 400) };
    let font_lyric = unsafe { make_font(init_font_px, 600) };
    let font_lyric_active = unsafe { make_font(init_font_px + 2, 700) };

    let data = Box::new(LyricsWndData {
        shared,
        is_fullscreen: false,
        opened_directly_fullscreen: false,
        saved_mini_rect: RECT {
            left: 560,
            top: 120,
            right: 1040,
            bottom: 500,
        },
        frameless_applied: init_frameless,
        topmost_applied: init_topmost,
        scroll_y: 0.0,
        manual_scroll_until_ms: 0,
        hover: HitBtn::None,
        bg_brush,
        font_header,
        font_meta,
        font_lyric,
        font_lyric_active,
        cached_font_px: init_font_px,
        timer_running: false,
    });

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(data) as isize);
    }
    if init_topmost {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    Ok(LyricsWindowHandle(hwnd.0 as isize))
}

unsafe extern "system" fn lyrics_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut LyricsWndData;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let data = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_LYRICS_OPEN_MINI => {
            data.opened_directly_fullscreen = false;
            if data.is_fullscreen {
                set_fullscreen(hwnd, data, false);
            }
            apply_style_settings(hwnd, data);
            let is_playing = data.shared.lock().map(|s| s.is_playing).unwrap_or(false);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            data.update_timer(hwnd, is_playing);
            LRESULT(0)
        }

        WM_LYRICS_OPEN_FULL => {
            data.opened_directly_fullscreen = !unsafe { IsWindowVisible(hwnd) }.as_bool();
            if !data.is_fullscreen {
                set_fullscreen(hwnd, data, true);
            }
            let is_playing = data.shared.lock().map(|s| s.is_playing).unwrap_or(false);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            data.update_timer(hwnd, is_playing);
            LRESULT(0)
        }

        WM_LYRICS_APPLY_SETTINGS => {
            apply_style_settings(hwnd, data);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_LYRICS_DATA => {
            let is_playing = data.shared.lock().map(|s| s.is_playing).unwrap_or(false);
            data.manual_scroll_until_ms = 0;
            data.update_timer(hwnd, is_playing);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == TIMER_ANIM_ID {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_SIZE => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE_CODE {
                if data.is_fullscreen && !data.opened_directly_fullscreen {
                    set_fullscreen(hwnd, data, false);
                } else {
                    if data.is_fullscreen {
                        set_fullscreen(hwnd, data, false);
                    }
                    hide_lyrics(hwnd, data);
                }
                return LRESULT(0);
            }
            if wparam.0 == VK_F11_CODE {
                let next = !data.is_fullscreen;
                set_fullscreen(hwnd, data, next);
                return LRESULT(0);
            }
            LRESULT(0)
        }

        WM_LBUTTONDBLCLK | WM_NCLBUTTONDBLCLK => {
            let next = !data.is_fullscreen;
            set_fullscreen(hwnd, data, next);
            LRESULT(0)
        }

        WM_NCHITTEST => {
            if data.frameless_applied && !data.is_fullscreen {
                let mut client = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &raw mut client);
                }
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let mut wr = RECT::default();
                unsafe {
                    let _ = GetWindowRect(hwnd, &raw mut wr);
                }
                let lx = pt.x - wr.left;
                let ly = pt.y - wr.top;
                let w = wr.right - wr.left;
                let h = wr.bottom - wr.top;
                let border = 8;

                if lx < border && ly < border {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if lx >= w - border && ly < border {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if lx < border && ly >= h - border {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if lx >= w - border && ly >= h - border {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if lx < border {
                    return LRESULT(HTLEFT as isize);
                }
                if lx >= w - border {
                    return LRESULT(HTRIGHT as isize);
                }
                if ly < border {
                    return LRESULT(HTTOP as isize);
                }
                if ly >= h - border {
                    return LRESULT(HTBOTTOM as isize);
                }

                pt.x -= wr.left;
                pt.y -= wr.top;
                if pt.y < 46
                    && !pt_in_rect(&data.rect_btn_full(client.right), pt.x, pt.y)
                    && !pt_in_rect(&data.rect_btn_close(client.right), pt.x, pt.y)
                {
                    return LRESULT(HTCAPTION as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        WM_MOUSEMOVE => {
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &raw mut client);
            }
            let (x, y) = lparam_xy(lparam);
            let zone = if pt_in_rect(&data.rect_btn_full(client.right), x, y) {
                HitBtn::ToggleFullscreen
            } else if pt_in_rect(&data.rect_btn_close(client.right), x, y) {
                HitBtn::Close
            } else {
                HitBtn::None
            };
            if zone != data.hover {
                data.hover = zone;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &raw mut client);
            }
            let (x, y) = lparam_xy(lparam);
            if pt_in_rect(&data.rect_btn_full(client.right), x, y) {
                let next = !data.is_fullscreen;
                set_fullscreen(hwnd, data, next);
            } else if pt_in_rect(&data.rect_btn_close(client.right), x, y) {
                if data.is_fullscreen {
                    set_fullscreen(hwnd, data, false);
                }
                hide_lyrics(hwnd, data);
            } else {
                data.manual_scroll_until_ms = 0;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
            data.scroll_y = (data.scroll_y - (delta as f32 * 0.45)).max(0.0);
            data.manual_scroll_until_ms = smtc::now_unix_ms() + 3500;
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_CLOSE => {
            if data.is_fullscreen {
                set_fullscreen(hwnd, data, false);
            }
            hide_lyrics(hwnd, data);
            LRESULT(0)
        }

        WM_PAINT => {
            paint_lyrics(hwnd, data);
            LRESULT(0)
        }

        WM_DESTROY => {
            let boxed = unsafe { Box::from_raw(ptr) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if boxed.timer_running {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
                }
                let _ = DeleteObject(boxed.bg_brush.into());
                let _ = DeleteObject(boxed.font_header.into());
                let _ = DeleteObject(boxed.font_meta.into());
                let _ = DeleteObject(boxed.font_lyric.into());
                let _ = DeleteObject(boxed.font_lyric_active.into());
            }
            LRESULT(0)
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn hide_lyrics(hwnd: HWND, data: &mut LyricsWndData) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    data.update_timer(hwnd, false);
}

fn apply_style_settings(hwnd: HWND, data: &mut LyricsWndData) {
    let (frameless, topmost, font_px, lang) = data
        .shared
        .lock()
        .map(|s| {
            (
                s.settings.frameless,
                s.settings.topmost,
                s.settings.font_size,
                s.settings.lang,
            )
        })
        .unwrap_or((false, false, 28, Lang::En));

    data.rebuild_lyric_fonts(font_px);

    let title_pcw = match lang {
        Lang::Ru => w!("SMTC · Текст"),
        Lang::En => w!("SMTC · Lyrics"),
    };
    unsafe {
        let _ = SetWindowTextW(hwnd, title_pcw);
    }

    if !data.is_fullscreen && frameless != data.frameless_applied {
        data.frameless_applied = frameless;
        let new_style = if frameless {
            WS_POPUP | WS_THICKFRAME
        } else {
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME
        };
        let visible_bit = if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            WS_VISIBLE_BIT
        } else {
            0
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (new_style.0 | visible_bit) as isize);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }

    if topmost != data.topmost_applied || data.is_fullscreen {
        data.topmost_applied = topmost;
        let z = if topmost || data.is_fullscreen {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

const WS_VISIBLE_BIT: u32 = 0x1000_0000;

fn set_fullscreen(hwnd: HWND, data: &mut LyricsWndData, full: bool) {
    if data.is_fullscreen == full {
        return;
    }

    let visible_bit = if unsafe { IsWindowVisible(hwnd) }.as_bool() {
        WS_VISIBLE_BIT
    } else {
        0
    };

    if full {
        let mut cur = RECT::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &raw mut cur);
        }
        if cur.right - cur.left > 100 && cur.bottom - cur.top > 100 {
            data.saved_mini_rect = cur;
        }

        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = GetMonitorInfoW(hmon, &raw mut mi);
        }
        let mr = mi.rcMonitor;

        data.is_fullscreen = true;
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP.0 | visible_bit) as isize);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                mr.left,
                mr.top,
                mr.right - mr.left,
                mr.bottom - mr.top,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
    } else {
        data.is_fullscreen = false;
        let frameless = data
            .shared
            .lock()
            .map(|s| s.settings.frameless)
            .unwrap_or(false);
        data.frameless_applied = frameless;
        let style = if frameless {
            WS_POPUP | WS_THICKFRAME
        } else {
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME
        };
        let z = if data.topmost_applied {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let r = data.saved_mini_rect;
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (style.0 | visible_bit) as isize);
            let _ = SetWindowPos(
                hwnd,
                Some(z),
                r.left,
                r.top,
                (r.right - r.left).max(320),
                (r.bottom - r.top).max(240),
                SWP_FRAMECHANGED,
            );
        }
    }
}

fn paint_lyrics(hwnd: HWND, data: &mut LyricsWndData) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &raw mut client);
    }
    let w = client.right - client.left;
    let h = client.bottom - client.top;
    if w <= 0 || h <= 0 {
        unsafe {
            let _ = EndPaint(hwnd, &ps);
        }
        return;
    }

    let snap = data
        .shared
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| {
            LyricsSharedState::new(LyricsVisualSettings {
                lang: Lang::En,
                font_size: 28,
                align: LyricsAlign::Center,
                word_sync: true,
                frameless: false,
                topmost: false,
                dim: LyricsDimLevel::Medium,
                offset_ms: 0,
            })
        });

    let lang = snap.settings.lang;
    data.rebuild_lyric_fonts(snap.settings.font_size);

    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let mem_bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
    let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };

    unsafe {
        FillRect(mem_dc, &client, data.bg_brush);
        SetBkMode(mem_dc, TRANSPARENT);
    }

    let header_h = 48;
    let pad_x = if data.is_fullscreen { (w / 7).max(48) } else { 24 };
    let content_w = (w - pad_x * 2).max(120);

    let now_ms = smtc::now_unix_ms();
    let song_pos_ms = snap.current_song_pos_ms();

    if snap.loading {
        let msg_r = RECT {
            left: pad_x,
            top: header_h,
            right: w - pad_x,
            bottom: h,
        };
        draw_single_line(
            mem_dc,
            data.font_header,
            COL_MUTED,
            &msg_r,
            pick(
                lang,
                "Поиск текста (Better Lyrics / LRCLIB / Musixmatch)...",
                "Searching lyrics (Better Lyrics / LRCLIB / Musixmatch)...",
            ),
            true,
        );
    } else if let Some(lyrics) = &snap.lyrics {
        let active_idx = if lyrics.synced && song_pos_ms >= 0 {
            find_active_line(&lyrics.lines, song_pos_ms)
        } else {
            None
        };

        let dim_past = match snap.settings.dim {
            LyricsDimLevel::Soft => COLORREF(0x0072_6C6C),
            LyricsDimLevel::Medium => COLORREF(0x0048_4343),
            LyricsDimLevel::Strong => COLORREF(0x002A_2626),
        };
        let dim_future = match snap.settings.dim {
            LyricsDimLevel::Soft => COLORREF(0x0096_9090),
            LyricsDimLevel::Medium => COLORREF(0x0066_6060),
            LyricsDimLevel::Strong => COLORREF(0x0038_3434),
        };

        let line_gap = (snap.settings.font_size / 2 + 4).max(14);
        let mut heights = Vec::with_capacity(lyrics.lines.len());
        let mut y_acc = 0i32;
        let mut target_scroll = data.scroll_y;

        for (i, line) in lyrics.lines.iter().enumerate() {
            let is_active = active_idx == Some(i);
            let font = if is_active {
                data.font_lyric_active
            } else {
                data.font_lyric
            };
            let lh = measure_wrapped_height(mem_dc, font, content_w, &line.text);
            if is_active && now_ms >= data.manual_scroll_until_ms {
                let viewport_mid = header_h + (h - header_h) / 3;
                target_scroll = (y_acc + lh / 2 - viewport_mid + header_h).max(0) as f32;
            }
            heights.push((y_acc, lh));
            y_acc += lh + line_gap;
        }

        if now_ms >= data.manual_scroll_until_ms {
            data.scroll_y += (target_scroll - data.scroll_y) * 0.18;
        }
        let max_scroll = (y_acc - (h - header_h - 40)).max(0) as f32;
        data.scroll_y = data.scroll_y.clamp(0.0, max_scroll);
        let scroll_px = data.scroll_y as i32;

        if lyrics.synced && song_pos_ms >= 0 {
            let in_intro = lyrics
                .lines
                .first()
                .is_some_and(|l| l.start_ms > 2500 && song_pos_ms < l.start_ms - 400);
            let in_interlude = active_idx.is_some_and(|ai| {
                let cur = &lyrics.lines[ai];
                let synth_end = if cur.words.is_empty() {
                    let span = (cur.end_ms - cur.start_ms)
                        .min((cur.text.chars().count() as i64 * 130).max(1800));
                    cur.start_ms + span
                } else {
                    cur.words.last().map(|w| w.end_ms).unwrap_or(cur.end_ms)
                };
                let next_start = lyrics
                    .lines
                    .get(ai + 1)
                    .map(|l| l.start_ms)
                    .unwrap_or(cur.end_ms);
                next_start - synth_end > 4000 && song_pos_ms > synth_end + 600
            });

            if in_intro || in_interlude {
                let dot_y = if in_intro {
                    header_h + 26
                } else if let Some(ai) = active_idx {
                    let (raw_y, lh) = heights[ai];
                    (header_h + 18 + raw_y + lh + 6 - scroll_px).max(header_h + 16)
                } else {
                    header_h + 26
                };
                draw_instrumental_dots(
                    mem_dc,
                    pad_x,
                    content_w,
                    dot_y,
                    now_ms,
                    snap.settings.align == LyricsAlign::Center,
                );
            }
        }

        for (i, line) in lyrics.lines.iter().enumerate() {
            let (raw_y, lh) = heights[i];
            let lift = if active_idx == Some(i) { -2 } else { 0 };
            let draw_y = header_h + 18 + raw_y - scroll_px + lift;
            if draw_y + lh < header_h || draw_y > h {
                continue;
            }

            let is_active = active_idx == Some(i);
            let font = if is_active {
                data.font_lyric_active
            } else {
                data.font_lyric
            };

            if is_active && lyrics.synced && snap.settings.word_sync && song_pos_ms >= 0 {
                let words = synthesize_words(line);
                if !words.is_empty() {
                    draw_karaoke_wipe_line(
                        mem_dc,
                        font,
                        pad_x,
                        draw_y,
                        content_w,
                        &words,
                        song_pos_ms,
                        snap.settings.align == LyricsAlign::Center,
                    );
                    continue;
                }
            }

            let col = if is_active || !lyrics.synced {
                COL_WHITE
            } else if active_idx.is_some_and(|ai| i < ai) {
                dim_past
            } else {
                dim_future
            };

            let mut r = RECT {
                left: pad_x,
                top: draw_y,
                right: w - pad_x,
                bottom: draw_y + lh + 4,
            };
            let align_flag = if snap.settings.align == LyricsAlign::Center {
                DT_CENTER
            } else {
                DT_LEFT
            };
            let mut wide: Vec<u16> = line.text.encode_utf16().collect();
            unsafe {
                let old_f = SelectObject(mem_dc, font.into());
                SetTextColor(mem_dc, col);
                DrawTextW(mem_dc, &mut wide, &mut r, align_flag | DT_WORDBREAK);
                SelectObject(mem_dc, old_f);
            }
        }
    } else {
        let msg_r = RECT {
            left: pad_x,
            top: header_h,
            right: w - pad_x,
            bottom: h,
        };
        let hint = if snap.is_playing {
            pick(lang, "Текст для этого трека не найден", "Lyrics not found for this track")
        } else {
            pick(lang, "Включи музыку, чтобы увидеть текст", "Play music to see lyrics")
        };
        draw_single_line(mem_dc, data.font_header, COL_MUTED, &msg_r, hint, true);
    }

    let bar_rect = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: header_h,
    };
    let bar_brush = unsafe { CreateSolidBrush(COL_BAR) };
    let border_brush = unsafe { CreateSolidBrush(COL_BORDER) };
    unsafe {
        FillRect(mem_dc, &bar_rect, bar_brush);
        let line_r = RECT {
            left: 0,
            top: header_h - 1,
            right: w,
            bottom: header_h,
        };
        FillRect(mem_dc, &line_r, border_brush);
        let _ = DeleteObject(bar_brush.into());
        let _ = DeleteObject(border_brush.into());
    }

    let title_str = if snap.artist.is_empty() {
        snap.title.clone()
    } else {
        format!("{} — {}", snap.artist, snap.title)
    };
    let title_r = RECT {
        left: 14,
        top: 6,
        right: w - 84,
        bottom: 26,
    };
    draw_single_line(mem_dc, data.font_header, COL_WHITE, &title_r, &title_str, false);

    let sub_str = match &snap.lyrics {
        Some(l) if l.word_synced => format!(
            "{} · {}",
            l.source,
            pick(lang, "Бегущий тайминг (TTML)", "Word sync (TTML)")
        ),
        Some(l) if l.synced => format!(
            "{} · {}",
            l.source,
            pick(lang, "Бегущий тайминг (LRC)", "Line sync (LRC)")
        ),
        Some(l) => format!("{} · {}", l.source, pick(lang, "Текст", "Plain text")),
        None => pick(
            lang,
            "F11: Полный экран · Esc: Выход",
            "F11: Fullscreen · Esc: Exit",
        )
        .to_string(),
    };
    let sub_r = RECT {
        left: 14,
        top: 26,
        right: w - 84,
        bottom: 43,
    };
    draw_single_line(mem_dc, data.font_meta, COL_MUTED, &sub_r, &sub_str, false);

    let full_r = data.rect_btn_full(w);
    let (full_bg, full_fg) = if data.hover == HitBtn::ToggleFullscreen {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN, COL_WHITE)
    };
    draw_round_btn(mem_dc, &full_r, full_bg, COL_BORDER);
    draw_single_line(
        mem_dc,
        data.font_header,
        full_fg,
        &full_r,
        if data.is_fullscreen { "🗗" } else { "⛶" },
        true,
    );

    let close_r = data.rect_btn_close(w);
    let (close_bg, close_fg) = if data.hover == HitBtn::Close {
        (COL_WHITE, COL_BLACK)
    } else {
        (COL_BTN, COL_WHITE)
    };
    draw_round_btn(mem_dc, &close_r, close_bg, COL_BORDER);
    draw_single_line(mem_dc, data.font_header, close_fg, &close_r, "✕", true);

    unsafe {
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn synthesize_words(line: &LyricLine) -> Vec<LyricWord> {
    if !line.words.is_empty() {
        return line.words.clone();
    }
    let total_chars = line.text.chars().count().max(1) as i64;
    let raw_dur = (line.end_ms - line.start_ms).max(400);
    let span = raw_dur.min((total_chars * 130).max(1800));

    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in line.text.chars() {
        cur.push(ch);
        if ch.is_whitespace() && !cur.trim().is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut acc_chars = 0i64;
    for tok in tokens {
        let len = tok.chars().count().max(1) as i64;
        let ws = line.start_ms + (span * acc_chars) / total_chars;
        acc_chars += len;
        let we = line.start_ms + (span * acc_chars) / total_chars;
        out.push(LyricWord {
            start_ms: ws,
            end_ms: we.max(ws + 40),
            text: tok,
        });
    }
    out
}

fn draw_instrumental_dots(
    hdc: HDC,
    pad_x: i32,
    content_w: i32,
    y: i32,
    now_ms: i64,
    centered: bool,
) {
    let base_x = if centered {
        pad_x + content_w / 2 - 20
    } else {
        pad_x
    };
    let phase = (now_ms as f64 / 350.0) as f32;
    for i in 0..3 {
        let pulse = ((phase - i as f32 * 0.9).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let c = (90.0 + pulse * 165.0).round() as u32;
        let col = COLORREF(c | (c << 8) | (c << 16));
        let x = base_x + i * 16;
        let r = 4 + (pulse * 1.5).round() as i32;
        unsafe {
            let brush = CreateSolidBrush(col);
            let pen = CreatePen(PS_SOLID, 1, col);
            let old_b = SelectObject(hdc, brush.into());
            let old_p = SelectObject(hdc, pen.into());
            let _ = Ellipse(hdc, x, y, x + r * 2, y + r * 2);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(pen.into());
        }
    }
}

fn find_active_line(lines: &[LyricLine], pos_ms: i64) -> Option<usize> {
    let mut best = None;
    for (i, line) in lines.iter().enumerate() {
        if line.start_ms >= 0 && line.start_ms <= pos_ms {
            best = Some(i);
        } else if line.start_ms > pos_ms {
            break;
        }
    }
    best
}

fn measure_wrapped_height(hdc: HDC, font: HFONT, max_w: i32, text: &str) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return 24;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: max_w,
        bottom: 0,
    };
    unsafe {
        let old_f = SelectObject(hdc, font.into());
        DrawTextW(hdc, &mut wide, &mut r, DT_CALCRECT | DT_WORDBREAK);
        SelectObject(hdc, old_f);
    }
    (r.bottom - r.top).max(24)
}

#[allow(clippy::too_many_arguments)]
fn draw_karaoke_wipe_line(
    hdc: HDC,
    font: HFONT,
    start_x: i32,
    start_y: i32,
    max_w: i32,
    words: &[LyricWord],
    pos_ms: i64,
    centered: bool,
) {
    let old_f = unsafe { SelectObject(hdc, font.into()) };

    let mut rows: Vec<(i32, i32, Vec<(usize, i32)>)> = Vec::new();
    let mut cur_row: Vec<(usize, i32)> = Vec::new();
    let mut cur_w = 0i32;
    let mut row_h = 32i32;

    for (idx, w) in words.iter().enumerate() {
        let wide: Vec<u16> = w.text.encode_utf16().collect();
        let mut sz = windows::Win32::Foundation::SIZE::default();
        if !wide.is_empty() {
            unsafe {
                let _ = GetTextExtentPoint32W(hdc, &wide, &raw mut sz);
            }
        }
        row_h = row_h.max(sz.cy + 4);
        if !cur_row.is_empty() && cur_w + sz.cx > max_w {
            rows.push((cur_w, row_h, std::mem::take(&mut cur_row)));
            cur_w = 0;
        }
        cur_row.push((idx, sz.cx));
        cur_w += sz.cx;
    }
    if !cur_row.is_empty() {
        rows.push((cur_w, row_h, cur_row));
    }

    let mut y = start_y;
    for (rw, rh, items) in rows {
        let mut x = if centered {
            start_x + (max_w - rw) / 2
        } else {
            start_x
        };

        for (idx, ww) in items {
            let word = &words[idx];
            let mut wide: Vec<u16> = word.text.encode_utf16().collect();
            let mut wr = RECT {
                left: x,
                top: y,
                right: x + ww + 4,
                bottom: y + rh,
            };

            let dur = (word.end_ms - word.start_ms).max(1) as f32;
            let progress = ((pos_ms - word.start_ms) as f32 / dur).clamp(0.0, 1.0);

            if progress >= 1.0 {
                unsafe {
                    SetTextColor(hdc, COL_WHITE);
                    DrawTextW(hdc, &mut wide, &mut wr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                }
            } else if progress <= 0.0 {
                unsafe {
                    SetTextColor(hdc, COL_UNLIT_WORD);
                    DrawTextW(hdc, &mut wide, &mut wr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                }
            } else {
                unsafe {
                    SetTextColor(hdc, COL_UNLIT_WORD);
                    DrawTextW(hdc, &mut wide, &mut wr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                    let saved = SaveDC(hdc);
                    let wipe_r = x + ((ww as f32) * progress).round() as i32;
                    IntersectClipRect(hdc, x, y, wipe_r, y + rh);
                    SetTextColor(hdc, COL_WHITE);
                    DrawTextW(hdc, &mut wide, &mut wr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    let _ = RestoreDC(hdc, saved);
                }
            }

            x += ww;
        }
        y += rh;
    }

    unsafe {
        SelectObject(hdc, old_f);
    }
}

fn draw_round_btn(hdc: HDC, r: &RECT, fill: COLORREF, border: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, 6, 6);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

fn draw_single_line(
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
        let old_f = SelectObject(hdc, font.into());
        SetTextColor(hdc, color);
        DrawTextW(hdc, &mut wide, &mut r, flags);
        SelectObject(hdc, old_f);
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

fn pt_in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn lparam_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}