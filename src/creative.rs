use crate::config::Config;
use crate::i18n::{Lang, pick};
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CreativeKind {
    AfterEffects,
    PremierePro,
    MediaEncoder,
    DaVinciResolve,
    CapCut,
    VegasPro,
    Photoshop,
    Illustrator,
    Blender,
    Cinema4D,
    Figma,
    FlStudio,
    AbletonLive,
    Reaper,
    Audacity,
    VsCode,
    UnrealEngine,
    Unity,
}

impl CreativeKind {
    pub fn short_name(self) -> &'static str {
        match self {
            Self::AfterEffects => "AE",
            Self::PremierePro => "Pr",
            Self::MediaEncoder => "AME",
            Self::DaVinciResolve => "Resolve",
            Self::CapCut => "CapCut",
            Self::VegasPro => "VEGAS",
            Self::Photoshop => "Ps",
            Self::Illustrator => "Ai",
            Self::Blender => "Blender",
            Self::Cinema4D => "C4D",
            Self::Figma => "Figma",
            Self::FlStudio => "FL",
            Self::AbletonLive => "Ableton",
            Self::Reaper => "Reaper",
            Self::Audacity => "Audacity",
            Self::VsCode => "VS Code",
            Self::UnrealEngine => "UE",
            Self::Unity => "Unity",
        }
    }

    pub fn full_name(self) -> &'static str {
        match self {
            Self::AfterEffects => "After Effects",
            Self::PremierePro => "Premiere Pro",
            Self::MediaEncoder => "Media Encoder",
            Self::DaVinciResolve => "DaVinci Resolve",
            Self::CapCut => "CapCut",
            Self::VegasPro => "VEGAS Pro",
            Self::Photoshop => "Photoshop",
            Self::Illustrator => "Illustrator",
            Self::Blender => "Blender",
            Self::Cinema4D => "Cinema 4D",
            Self::Figma => "Figma",
            Self::FlStudio => "FL Studio",
            Self::AbletonLive => "Ableton Live",
            Self::Reaper => "Reaper",
            Self::Audacity => "Audacity",
            Self::VsCode => "VS Code",
            Self::UnrealEngine => "Unreal Engine",
            Self::Unity => "Unity",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppInfo {
    pub kind: Option<CreativeKind>,
    pub exe_name: String,
    pub exe_path: String,
    pub display_name: String,
    pub project_name: String,
    pub ram_mb: u64,
}

#[derive(Debug, Clone)]
pub struct CapturableWindow {
    pub hwnd: isize,
    pub exe_name: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotTarget {
    Off,
    Foreground,
    Window {
        hwnd: isize,
        exe_name: String,
        title: String,
    },
}

impl ScreenshotTarget {
    pub fn button_label(&self, lang: Lang) -> String {
        match self {
            Self::Off => {
                pick(lang, "Выкл (авто-обложки / иконка)", "Off (auto covers / icon)").to_string()
            }
            Self::Foreground => {
                pick(lang, "Активное окно (экран сейчас)", "Active window (current screen)")
                    .to_string()
            }
            Self::Window {
                exe_name, title, ..
            } => format!("[{exe_name}] {title}"),
        }
    }
}

#[derive(Debug, Default)]
pub struct CreativeScan {
    pub apps: Vec<AppInfo>,
    pub focused_exe: Option<String>,
    pub foreground_other: Option<AppInfo>,
}

struct EnumCreativeState<'a> {
    fg_hwnd: HWND,
    self_hwnd: isize,
    detect_all: bool,
    ignored_apps: &'a [String],
    lang: Lang,
    scan: CreativeScan,
}

pub fn format_ram(ram_mb: u64) -> String {
    if ram_mb >= 1024 {
        format!("{:.1} GB", ram_mb as f64 / 1024.0)
    } else {
        format!("{ram_mb} MB")
    }
}

pub fn scan_apps(
    self_hwnd: HWND,
    detect_all: bool,
    ignored_apps: &[String],
    lang: Lang,
) -> CreativeScan {
    let mut state = EnumCreativeState {
        fg_hwnd: unsafe { GetForegroundWindow() },
        self_hwnd: self_hwnd.0 as isize,
        detect_all,
        ignored_apps,
        lang,
        scan: CreativeScan::default(),
    };
    let ptr = (&raw mut state) as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_creative_cb), LPARAM(ptr));
    }
    state.scan
}

struct ListEnumState {
    exclude_hwnd: isize,
    items: Vec<CapturableWindow>,
}

pub fn list_capturable_windows(exclude_hwnd: HWND) -> Vec<CapturableWindow> {
    let mut state = ListEnumState {
        exclude_hwnd: exclude_hwnd.0 as isize,
        items: Vec::with_capacity(24),
    };
    let ptr = (&raw mut state) as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_list_cb), LPARAM(ptr));
    }
    state.items
}

pub fn resolve_screenshot_hwnd(target: &ScreenshotTarget, self_hwnd: HWND) -> Option<(HWND, String)> {
    match target {
        ScreenshotTarget::Off => None,
        ScreenshotTarget::Foreground => {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() || fg == self_hwnd || unsafe { IsIconic(fg) }.as_bool() {
                return None;
            }
            let title = get_window_title(fg);
            if title.trim().is_empty() {
                return None;
            }
            Some((fg, title))
        }
        ScreenshotTarget::Window { hwnd, title, .. } => {
            let h = HWND(*hwnd as *mut _);
            if !unsafe { IsWindow(Some(h)) }.as_bool()
                || !unsafe { IsWindowVisible(h) }.as_bool()
                || unsafe { IsIconic(h) }.as_bool()
            {
                return None;
            }
            let live_title = get_window_title(h);
            Some((
                h,
                if live_title.is_empty() {
                    title.clone()
                } else {
                    live_title
                },
            ))
        }
    }
}

unsafe extern "system" fn enum_list_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut ListEnumState) };
    if (hwnd.0 as isize) == state.exclude_hwnd {
        return BOOL(1);
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &raw mut r) }.is_err() {
        return BOOL(1);
    }
    if (r.right - r.left) < 160 || (r.bottom - r.top) < 100 {
        return BOOL(1);
    }

    let title = get_window_title(hwnd);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let exe_path = pid_exe_path(pid).unwrap_or_default();
    let exe_name = Path::new(&exe_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app.exe")
        .to_string();

    if is_system_shell_exe(&exe_name.to_lowercase()) {
        return BOOL(1);
    }

    state.items.push(CapturableWindow {
        hwnd: hwnd.0 as isize,
        exe_name,
        title,
    });
    BOOL(1)
}

unsafe extern "system" fn enum_creative_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut EnumCreativeState<'_>) };
    if (hwnd.0 as isize) == state.self_hwnd || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return BOOL(1);
    }

    let Some((exe_name, exe_path, handle)) = open_pid_info(pid) else {
        return BOOL(1);
    };
    let exe_lower = exe_name.to_lowercase();

    if is_system_shell_exe(&exe_lower) || Config::is_app_ignored(state.ignored_apps, &exe_lower) {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return BOOL(1);
    }

    let title = get_window_title(hwnd);
    if title.trim().is_empty() {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return BOOL(1);
    }

    let is_fg = hwnd == state.fg_hwnd;
    let kind_opt = classify_exe(&exe_lower);

    if let Some(kind) = kind_opt {
        if !is_main_title_for(kind, &title) {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return BOOL(1);
        }

        let ram_mb = read_ram_mb(handle);
        unsafe {
            let _ = CloseHandle(handle);
        }

        if is_fg {
            state.scan.focused_exe = Some(exe_lower.clone());
        }
        if !state
            .scan
            .apps
            .iter()
            .any(|a| a.exe_name.eq_ignore_ascii_case(&exe_name))
        {
            state.scan.apps.push(AppInfo {
                kind: Some(kind),
                exe_name,
                exe_path,
                display_name: kind.full_name().to_string(),
                project_name: parse_project_title(kind, &title, state.lang),
                ram_mb,
            });
        }
        return BOOL(1);
    }

    if state.detect_all && is_fg && state.scan.foreground_other.is_none() {
        let mut r = RECT::default();
        let big_enough = unsafe { GetWindowRect(hwnd, &raw mut r) }.is_ok()
            && (r.right - r.left) >= 200
            && (r.bottom - r.top) >= 120;
        let ram_mb = read_ram_mb(handle);
        unsafe {
            let _ = CloseHandle(handle);
        }

        if big_enough {
            let display_name = prettify_exe_name(&exe_name);
            state.scan.focused_exe = Some(exe_lower);
            state.scan.foreground_other = Some(AppInfo {
                kind: None,
                exe_name,
                exe_path,
                display_name,
                project_name: title.trim().to_string(),
                ram_mb,
            });
        }
        return BOOL(1);
    }

    unsafe {
        let _ = CloseHandle(handle);
    }
    BOOL(1)
}

fn read_ram_mb(handle: HANDLE) -> u64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    if unsafe { K32GetProcessMemoryInfo(handle, &raw mut pmc, pmc.cb) }.as_bool() {
        (pmc.WorkingSetSize / (1024 * 1024)) as u64
    } else {
        0
    }
}

fn open_pid_info(pid: u32) -> Option<(String, String, HANDLE)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();

    if ok {
        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        if let Some(exe_name) = Path::new(&full_path)
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
        {
            return Some((exe_name, full_path, handle));
        }
    }

    unsafe {
        let _ = CloseHandle(handle);
    }
    None
}

fn pid_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }
    if ok {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

fn is_system_shell_exe(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "explorer.exe"
            | "searchhost.exe"
            | "shellexperiencehost.exe"
            | "startmenuexperiencehost.exe"
            | "textinputhost.exe"
            | "applicationframehost.exe"
            | "lockapp.exe"
            | "taskmgr.exe"
            | "dwm.exe"
            | "discord.exe"
            | "discordptb.exe"
            | "discordcanary.exe"
            | "smtc.exe"
            | "smtc-discord-rpc.exe"
    )
}

fn prettify_exe_name(exe_name: &str) -> String {
    let stem = exe_name
        .strip_suffix(".exe")
        .or_else(|| exe_name.strip_suffix(".EXE"))
        .unwrap_or(exe_name);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().to_string() + chars.as_str(),
        None => exe_name.to_string(),
    }
}

fn classify_exe(exe: &str) -> Option<CreativeKind> {
    match exe {
        "afterfx.exe" => Some(CreativeKind::AfterEffects),
        "adobe premiere pro.exe" => Some(CreativeKind::PremierePro),
        "adobe media encoder.exe" => Some(CreativeKind::MediaEncoder),
        "resolve.exe" => Some(CreativeKind::DaVinciResolve),
        "capcut.exe" => Some(CreativeKind::CapCut),
        s if s.starts_with("vegas") && s.ends_with(".exe") => Some(CreativeKind::VegasPro),
        "photoshop.exe" => Some(CreativeKind::Photoshop),
        "illustrator.exe" => Some(CreativeKind::Illustrator),
        "blender.exe" => Some(CreativeKind::Blender),
        "cinema 4d.exe" => Some(CreativeKind::Cinema4D),
        "figma.exe" => Some(CreativeKind::Figma),
        "fl64.exe" | "fl64 (scaled).exe" | "fl32.exe" | "fl.exe" => Some(CreativeKind::FlStudio),
        s if s.starts_with("ableton live") && s.ends_with(".exe") => Some(CreativeKind::AbletonLive),
        "reaper.exe" => Some(CreativeKind::Reaper),
        "audacity.exe" => Some(CreativeKind::Audacity),
        "code.exe" => Some(CreativeKind::VsCode),
        "unrealeditor.exe" => Some(CreativeKind::UnrealEngine),
        "unity.exe" => Some(CreativeKind::Unity),
        _ => None,
    }
}

fn is_main_title_for(kind: CreativeKind, title: &str) -> bool {
    let t = title.to_lowercase();
    match kind {
        CreativeKind::AfterEffects => t.contains("after effects"),
        CreativeKind::PremierePro => t.contains("premiere pro"),
        CreativeKind::MediaEncoder => t.contains("media encoder"),
        CreativeKind::DaVinciResolve => t.contains("davinci resolve"),
        CreativeKind::FlStudio => t.contains("fl studio"),
        CreativeKind::AbletonLive => t.contains("ableton"),
        CreativeKind::VsCode => t.contains("visual studio code"),
        CreativeKind::Blender => t.contains("blender"),
        CreativeKind::Cinema4D => t.contains("cinema 4d"),
        _ => title.trim().len() >= 3,
    }
}

fn parse_project_title(kind: CreativeKind, title: &str, lang: Lang) -> String {
    let clean = title.trim();
    match kind {
        CreativeKind::AfterEffects | CreativeKind::PremierePro | CreativeKind::DaVinciResolve => {
            if let Some((_, rest)) = clean.split_once(" - ") {
                let name = rest.trim().rsplit(['\\', '/']).next().unwrap_or(rest).trim();
                if !name.is_empty() {
                    return name.to_string();
                }
            }
            pick(lang, "Без проекта", "No project").to_string()
        }
        CreativeKind::FlStudio
        | CreativeKind::VsCode
        | CreativeKind::Reaper
        | CreativeKind::AbletonLive => {
            if let Some((left, _)) = clean.rsplit_once(" - ") {
                let name = left.trim().rsplit(['\\', '/']).next().unwrap_or(left).trim();
                if !name.is_empty() {
                    return name.to_string();
                }
            }
            pick(lang, "Пустой проект", "Empty project").to_string()
        }
        CreativeKind::Blender => {
            if let Some(rest) = clean.strip_prefix("Blender [")
                && let Some((inside, _)) = rest.split_once(']')
            {
                let name = inside.rsplit(['\\', '/']).next().unwrap_or(inside).trim();
                if !name.is_empty() {
                    return name.to_string();
                }
            }
            clean.to_string()
        }
        CreativeKind::MediaEncoder => pick(lang, "Рендер / Экспорт", "Rendering / Export").to_string(),
        _ => {
            if let Some((left, _)) = clean.rsplit_once(" - ") {
                let trimmed = left.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
            clean.to_string()
        }
    }
}

fn get_window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}