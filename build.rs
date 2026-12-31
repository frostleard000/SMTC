use std::fs;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=icon.ico");

    if !Path::new("icon.ico").exists() {
        let _ = fs::write("icon.ico", generate_bw_ico());
    }

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("icon.ico", "1");
        res.set("ProductName", "SMTC");
        res.set("FileDescription", "SMTC");
        res.compile().expect("failed to compile Windows icon resource");
    }
}

fn generate_bw_ico() -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let bytes_in_res = (40 + W * H * 4 + 128) as u32;
    let mut ico = Vec::with_capacity(22 + bytes_in_res as usize);

    // ICONDIR (6) + ICONDIRENTRY (16)
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&[W as u8, H as u8, 0, 0, 1, 0, 32, 0]);
    ico.extend_from_slice(&bytes_in_res.to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());

    // BITMAPINFOHEADER (40)
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&(W as i32).to_le_bytes());
    ico.extend_from_slice(&((H * 2) as i32).to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&((W * H * 4) as u32).to_le_bytes());
    ico.extend_from_slice(&[0u8; 16]);

    for y in (0..H as i32).rev() {
        for x in 0..W as i32 {
            let dx = (x - 15).abs().max(0) - 9;
            let dy = (y - 15).abs().max(0) - 9;
            let inside = if dx > 0 && dy > 0 {
                dx * dx + dy * dy <= 36
            } else {
                (1..=30).contains(&x) && (1..=30).contains(&y)
            };

            if !inside {
                ico.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let is_bar = (8..=11).contains(&x) && (14..=24).contains(&y)
                || (14..=17).contains(&x) && (8..=24).contains(&y)
                || (20..=23).contains(&x) && (12..=24).contains(&y);

            if is_bar {
                ico.extend_from_slice(&[255, 255, 255, 255]);
            } else {
                ico.extend_from_slice(&[12, 12, 12, 255]);
            }
        }
    }

    ico.extend_from_slice(&[0u8; 128]);
    ico
}