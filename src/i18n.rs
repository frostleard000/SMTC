use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::core::w;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn toggle(self) -> Self {
        match self {
            Self::Ru => Self::En,
            Self::En => Self::Ru,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ru => "Русский",
            Self::En => "English",
        }
    }

    pub fn detect_system() -> Self {
        let mut hkey = HKEY::default();
        let res = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!(r"Control Panel\International"),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        };
        if res != ERROR_SUCCESS {
            return Self::En;
        }

        let mut buf = [0u8; 64];
        let mut byte_len = buf.len() as u32;
        let qres = unsafe {
            RegQueryValueExW(
                hkey,
                w!("LocaleName"),
                None,
                None,
                Some(buf.as_mut_ptr()),
                Some(&mut byte_len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if qres != ERROR_SUCCESS || byte_len < 4 {
            return Self::En;
        }

        let u16_len = (byte_len as usize / 2).min(buf.len() / 2);
        let mut wide = Vec::with_capacity(u16_len);
        for chunk in buf[..u16_len * 2].chunks_exact(2) {
            let ch = u16::from_le_bytes([chunk[0], chunk[1]]);
            if ch == 0 {
                break;
            }
            wide.push(ch);
        }
        let locale = String::from_utf16_lossy(&wide).to_lowercase();
        if locale.starts_with("ru") {
            Self::Ru
        } else {
            Self::En
        }
    }
}

impl Default for Lang {
    fn default() -> Self {
        Self::detect_system()
    }
}

pub fn pick(lang: Lang, ru: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Ru => ru,
        Lang::En => en,
    }
}