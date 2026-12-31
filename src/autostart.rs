use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::w;

const RUN_SUBKEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE_NAME: windows::core::PCWSTR = w!("SMTC");

pub fn is_enabled() -> bool {
    let mut hkey = HKEY::default();
    let res = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey) };
    if res != ERROR_SUCCESS {
        return false;
    }

    let exists = unsafe {
        RegQueryValueExW(hkey, VALUE_NAME, None, None, None, None) == ERROR_SUCCESS
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    exists
}

pub fn set_enabled(enable: bool) {
    let mut hkey = HKEY::default();
    let res = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if res != ERROR_SUCCESS {
        return;
    }

    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes =
                unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
            unsafe {
                let _ = RegSetValueExW(hkey, VALUE_NAME, Some(0), REG_SZ, Some(bytes));
            }
        }
    } else {
        unsafe {
            let _ = RegDeleteValueW(hkey, VALUE_NAME);
        }
    }

    unsafe {
        let _ = RegCloseKey(hkey);
    }
}