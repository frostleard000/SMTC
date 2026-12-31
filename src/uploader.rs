use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, GetDIBits,
    GetObjectW, HALFTONE, ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, GetWindowRect, HICON, ICONINFO, IsIconic, IsWindow,
};
use windows::core::PCWSTR;

const LITTERBOX_API: &str = "https://litterbox.catbox.moe/resources/internals/api.php";
const ICON_TTL_SECS: u64 = 10 * 3600; // Перезаливаем раз в 10 часов (ссылка живёт 12 ч)

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedIcon {
    url: String,
    uploaded_at: u64,
}

pub struct MediaUploader {
    agent: Agent,
    cache_path: PathBuf,
    icon_cache: HashMap<String, CachedIcon>,
    last_screen_hash: u64,
    last_screen_url: Option<String>,
}

impl MediaUploader {
    pub fn new() -> Self {
        let config = Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .timeout_global(Some(Duration::from_secs(10)))
            .build();

        let cache_path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("icons_cache.toml")))
            .unwrap_or_else(|| PathBuf::from("icons_cache.toml"));

        let icon_cache = fs::read_to_string(&cache_path)
            .ok()
            .and_then(|s| toml::from_str::<HashMap<String, CachedIcon>>(&s).ok())
            .unwrap_or_default();

        Self {
            agent: config.into(),
            cache_path,
            icon_cache,
            last_screen_hash: 0,
            last_screen_url: None,
        }
    }

    pub fn invalidate_screenshot_cache(&mut self) {
        self.last_screen_hash = 0;
        self.last_screen_url = None;
    }

    pub fn upload_image_bytes(&self, bytes: &[u8], ttl: &str) -> Option<String> {
        if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
            return None;
        }
        let (filename, mime) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("image.png", "image/png")
        } else if bytes.starts_with(b"\xFF\xD8") {
            ("image.jpg", "image/jpeg")
        } else {
            ("image.webp", "image/webp")
        };

        let boundary = "----SmtcRpcUploadBoundary8f3a1b";
        let mut body = Vec::with_capacity(bytes.len() + 512);
        let _ = write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"reqtype\"\r\n\r\nfileupload\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"time\"\r\n\r\n{ttl}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"fileToUpload\"; filename=\"{filename}\"\r\n\
             Content-Type: {mime}\r\n\r\n"
        );
        body.extend_from_slice(bytes);
        let _ = write!(body, "\r\n--{boundary}--\r\n");

        let content_type = format!("multipart/form-data; boundary={boundary}");
        let resp = self
            .agent
            .post(LITTERBOX_API)
            .header("Content-Type", &content_type)
            .send(body.as_slice())
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let url = resp.trim();
        if url.starts_with("https://") {
            Some(url.to_string())
        } else {
            None
        }
    }

    pub fn get_or_upload_exe_icon(&mut self, exe_path: &str) -> Option<String> {
        if exe_path.trim().is_empty() {
            return None;
        }
        let key = exe_path.to_lowercase();
        let now = now_unix_secs();

        if let Some(entry) = self.icon_cache.get(&key)
            && now.saturating_sub(entry.uploaded_at) < ICON_TTL_SECS
        {
            return Some(entry.url.clone());
        }

        let png_bytes = extract_exe_icon_png(exe_path)?;
        let url = self.upload_image_bytes(&png_bytes, "12h")?;

        self.icon_cache.insert(
            key,
            CachedIcon {
                url: url.clone(),
                uploaded_at: now,
            },
        );
        if let Ok(serialized) = toml::to_string(&self.icon_cache) {
            let _ = fs::write(&self.cache_path, serialized);
        }

        Some(url)
    }

    pub fn capture_and_upload_window(&mut self, hwnd: HWND) -> Option<String> {
        let (rgb, w, h) = capture_window_rgb(hwnd, 480)?;
        let hash = fnv1a_hash(&rgb);

        if hash == self.last_screen_hash && self.last_screen_url.is_some() {
            return self.last_screen_url.clone();
        }

        let mut jpeg_bytes = Vec::with_capacity((w as usize * h as usize) / 4);
        let encoder = jpeg_encoder::Encoder::new(&mut jpeg_bytes, 82);
        encoder
            .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
            .ok()?;

        let url = self.upload_image_bytes(&jpeg_bytes, "1h")?;
        self.last_screen_hash = hash;
        self.last_screen_url = Some(url.clone());
        Some(url)
    }
}

fn extract_exe_icon_png(exe_path: &str) -> Option<Vec<u8>> {
    let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hicon = HICON::default();
    let extracted =
        unsafe { ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&raw mut hicon), None, 1) };
    if extracted == 0 || hicon.is_invalid() {
        return None;
    }

    let rgba_res = hicon_to_rgba(hicon);
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    let (rgba, w, h) = rgba_res?;

    let mut png_bytes = Vec::with_capacity(4096);
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }
    Some(png_bytes)
}

fn hicon_to_rgba(hicon: HICON) -> Option<(Vec<u8>, u32, u32)> {
    let mut ii = ICONINFO::default();
    unsafe {
        GetIconInfo(hicon, &raw mut ii).ok()?;
    }

    if ii.hbmColor.is_invalid() {
        unsafe {
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask.into());
            }
        }
        return None;
    }

    let mut bmp = BITMAP::default();
    let obj_ok = unsafe {
        GetObjectW(
            ii.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&raw mut bmp).cast()),
        )
    } > 0;

    let w = bmp.bmWidth;
    let h = bmp.bmHeight;
    if !obj_ok || w <= 0 || h <= 0 {
        unsafe {
            let _ = DeleteObject(ii.hbmColor.into());
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask.into());
            }
        }
        return None;
    }

    let screen_dc = unsafe { GetDC(None) };
    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let len = (w as usize) * (h as usize) * 4;
    let mut rgba = vec![0u8; len];
    let got_color = unsafe {
        GetDIBits(
            mem_dc,
            ii.hbmColor,
            0,
            h as u32,
            Some(rgba.as_mut_ptr().cast()),
            &raw mut bmi,
            DIB_RGB_COLORS,
        )
    };

    let mut has_alpha = false;
    if got_color > 0 {
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
            if px[3] != 0 {
                has_alpha = true;
            }
        }
    }

    // Если старая 24-битная иконка без альфа-канала — восстанавливаем прозрачность из hbmMask
    if got_color > 0 && !has_alpha && !ii.hbmMask.is_invalid() {
        let mut mask = vec![0u8; len];
        let got_mask = unsafe {
            GetDIBits(
                mem_dc,
                ii.hbmMask,
                0,
                h as u32,
                Some(mask.as_mut_ptr().cast()),
                &raw mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if got_mask > 0 {
            for (px, m) in rgba.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                px[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
    }

    unsafe {
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        let _ = DeleteObject(ii.hbmColor.into());
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
    }

    if got_color > 0 {
        Some((rgba, w as u32, h as u32))
    } else {
        None
    }
}

fn capture_window_rgb(hwnd: HWND, max_width: i32) -> Option<(Vec<u8>, u16, u16)> {
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return None;
    }

    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &raw mut rect).ok()?;
    }
    let src_w = rect.right - rect.left;
    let src_h = rect.bottom - rect.top;
    if src_w < 64 || src_h < 64 {
        return None;
    }

    let (dst_w, dst_h) = if src_w > max_width {
        (max_width, (src_h * max_width / src_w).max(16))
    } else {
        (src_w, src_h)
    };

    let screen_dc = unsafe { GetDC(None) };
    let src_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    let src_bmp = unsafe { CreateCompatibleBitmap(screen_dc, src_w, src_h) };
    let old_src = unsafe { SelectObject(src_dc, src_bmp.into()) };

    // PW_RENDERFULLCONTENT = 2 (корректно захватывает GPU-окна Chrome / Electron / AE)
    let printed = unsafe { PrintWindow(hwnd, src_dc, PRINT_WINDOW_FLAGS(2)) }.as_bool();
    if !printed {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::BitBlt(
                src_dc,
                0,
                0,
                src_w,
                src_h,
                Some(screen_dc),
                rect.left,
                rect.top,
                SRCCOPY,
            );
        }
    }

    let dst_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: dst_w,
            biHeight: -dst_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let dib_res = unsafe {
        CreateDIBSection(Some(dst_dc), &bmi, DIB_RGB_COLORS, &raw mut bits_ptr, None, 0)
    };

    let Ok(dst_bmp) = dib_res else {
        unsafe {
            SelectObject(src_dc, old_src);
            let _ = DeleteObject(src_bmp.into());
            let _ = DeleteDC(src_dc);
            let _ = DeleteDC(dst_dc);
            let _ = ReleaseDC(None, screen_dc);
        }
        return None;
    };

    let old_dst = unsafe { SelectObject(dst_dc, dst_bmp.into()) };
    unsafe {
        SetStretchBltMode(dst_dc, HALFTONE);
        let _ = StretchBlt(
            dst_dc,
            0,
            0,
            dst_w,
            dst_h,
            Some(src_dc),
            0,
            0,
            src_w,
            src_h,
            SRCCOPY,
        );
        let _ = GdiFlush();
    }

    let pixel_count = (dst_w as usize) * (dst_h as usize);
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    if !bits_ptr.is_null() {
        let raw = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), pixel_count * 4) };
        for px in raw.chunks_exact(4) {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }
    }

    unsafe {
        SelectObject(dst_dc, old_dst);
        let _ = DeleteObject(dst_bmp.into());
        let _ = DeleteDC(dst_dc);
        SelectObject(src_dc, old_src);
        let _ = DeleteObject(src_bmp.into());
        let _ = DeleteDC(src_dc);
        let _ = ReleaseDC(None, screen_dc);
    }

    if rgb.is_empty() {
        None
    } else {
        Some((rgb, dst_w as u16, dst_h as u16))
    }
}

fn fnv1a_hash(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}