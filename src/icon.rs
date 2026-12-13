//! Application icon backed by the embedded 64x64 RGBA asset (`assets/icon_64.rgba`),
//! keeping the window icon, tray icon, executable `.ico` resource, and README logo identical.

use std::mem::size_of;

use windows::core::BOOL;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    HGDIOBJ, RGBQUAD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, LoadIconW, HICON, ICONINFO, IDI_APPLICATION,
};

const ICON_64_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");
const SRC_SIZE: usize = 64;
const TRAY_SIZE: i32 = 32;

/// RGBA pixels of the icon, row-major from the top.
pub fn rgba(size: u32) -> Vec<u8> {
    if size as usize == SRC_SIZE && ICON_64_RGBA.len() == SRC_SIZE * SRC_SIZE * 4 {
        return ICON_64_RGBA.to_vec();
    }
    let dst = size as usize;
    let mut out = vec![0u8; dst * dst * 4];
    for y in 0..dst {
        for x in 0..dst {
            let sx = (x * SRC_SIZE / dst).min(SRC_SIZE - 1);
            let sy = (y * SRC_SIZE / dst).min(SRC_SIZE - 1);
            let si = (sy * SRC_SIZE + sx) * 4;
            let di = (y * dst + x) * 4;
            out[di..di + 4].copy_from_slice(&ICON_64_RGBA[si..si + 4]);
        }
    }
    out
}

/// 32x32 ARGB `HICON` for the system tray.
pub fn hicon() -> HICON {
    const SIZE: i32 = TRAY_SIZE;
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE,
        biHeight: -SIZE,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: 0,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        bmiColors: [RGBQUAD::default()],
    };

    unsafe {
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let colour = match CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) if !bits.is_null() => bitmap,
            _ => return LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        };

        let pixels = rgba(SIZE as u32);
        let target = std::slice::from_raw_parts_mut(bits as *mut u8, pixels.len());
        for (source, destination) in pixels.chunks_exact(4).zip(target.chunks_exact_mut(4)) {
            destination[0] = source[2];
            destination[1] = source[1];
            destination[2] = source[0];
            destination[3] = source[3];
        }

        let mask = CreateBitmap(SIZE, SIZE, 1, 1, None);
        let descriptor = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: colour,
        };

        let icon = CreateIconIndirect(&descriptor).unwrap_or_default();
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(colour.0));
        icon
    }
}
