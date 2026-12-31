use crate::i18n::{Lang, pick};
use crate::smtc::WorkerMsg;
use crate::ui::WindowHandle;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc::Sender};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, SW_SHOWNORMAL, WM_QUIT};
use windows::core::{PCWSTR, w};

pub fn setup_tray(
    config_path: PathBuf,
    ui: WindowHandle,
    tx: Sender<WorkerMsg>,
    lang: Lang,
) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let open_win_item = MenuItem::new(pick(lang, "Открыть окно", "Open window"), true, None);
    let restart_rpc_item =
        MenuItem::new(pick(lang, "Перезапустить RPC", "Restart RPC"), true, None);
    let open_cfg_item = MenuItem::new(
        pick(lang, "Открыть config.toml", "Open config.toml"),
        true,
        None,
    );
    let quit_item = MenuItem::new(pick(lang, "Выход", "Exit"), true, None);

    let open_win_id = open_win_item.id().clone();
    let restart_rpc_id = restart_rpc_item.id().clone();
    let open_cfg_id = open_cfg_item.id().clone();
    let quit_id = quit_item.id().clone();

    let menu = Menu::new();
    menu.append(&open_win_item)?;
    menu.append(&restart_rpc_item)?;
    menu.append(&open_cfg_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;

    let icon = Icon::from_resource(1, Some((32, 32)))
        .or_else(|_| Icon::from_resource(1, None))
        .or_else(|_| build_minimal_music_icon())?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("SMTC")
        .with_icon(icon)
        .build()?;

    let main_tid = unsafe { GetCurrentThreadId() };
    let tx = Mutex::new(tx);

    let menu_handler: Arc<dyn Fn(MenuEvent) + Send + Sync> = Arc::new(move |event: MenuEvent| {
        let id = event.id();
        if id == &open_win_id {
            ui.show();
        } else if id == &open_cfg_id {
            open_file(&config_path);
        } else if id == &restart_rpc_id {
            if let Ok(guard) = tx.lock() {
                let _ = guard.send(WorkerMsg::RestartRpc);
            }
        } else if id == &quit_id {
            if let Ok(guard) = tx.lock() {
                let _ = guard.send(WorkerMsg::Shutdown);
            }
            unsafe {
                let _ = PostThreadMessageW(main_tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    });
    MenuEvent::set_event_handler(Some(menu_handler));

    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            ui.show();
        }
    }));

    Ok(tray)
}

fn open_file(path: &PathBuf) {
    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR::from_raw(wide_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn build_minimal_music_icon() -> Result<Icon, tray_icon::BadIcon> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = ((y * SIZE + x) * 4) as usize;
            let dx = (x as i32 - 15).abs().max(0) - 9;
            let dy = (y as i32 - 15).abs().max(0) - 9;
            let inside_bg = if dx > 0 && dy > 0 {
                dx * dx + dy * dy <= 36
            } else {
                x >= 1 && x <= 30 && y >= 1 && y <= 30
            };

            if !inside_bg {
                continue;
            }

            let is_bar = (8..=11).contains(&x) && (14..=24).contains(&y)
                || (14..=17).contains(&x) && (8..=24).contains(&y)
                || (20..=23).contains(&x) && (12..=24).contains(&y);

            if is_bar {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 12;
                rgba[idx + 1] = 12;
                rgba[idx + 2] = 12;
                rgba[idx + 3] = 255;
            }
        }
    }

    Icon::from_rgba(rgba, SIZE, SIZE)
}