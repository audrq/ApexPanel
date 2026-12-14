//! Tepsi simgesi: 32x32 DIB üzerine GDI ile pil yüzdesi; yüzde bilinmiyorsa exe'deki logo.

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{RECT, TRUE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    DrawTextW, GdiFlush, GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CENTER,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_BOLD, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, LoadImageW, HICON, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR,
    SM_CXSMICON, SM_CYSMICON,
};

/// `build.rs`'in (winresource) gömdüğü exe simgesinin kaynak numarası.
pub const EXE_SIMGESI: u16 = 1;

const SIZE: i32 = 32;
const BG_NORMAL: [u8; 3] = [32, 32, 32];
const BG_WARN: [u8; 3] = [200, 30, 30];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Exe kaynağındaki logo, küçük simge boyutunda. `LR_SHARED` verilmez: her çağrı çağırana ait yeni
/// bir simge döndürür, `DestroyIcon` ile bırakılabilir. Kaynak yoksa null.
fn logo_icon() -> HICON {
    // SAFETY: kaynak numarası MAKEINTRESOURCE biçiminde verilir; öteki argümanlar düz değerlerdir.
    unsafe {
        LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            EXE_SIMGESI as usize as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        ) as HICON
    }
}

/// Yüzde sayısı yazan simge (`warn` iken kırmızı zemin); yüzde bilinmiyorsa logo (yüklenemezse "–").
/// Çağıran `DestroyIcon` ile bırakır. Başarısızlıkta null döner.
pub fn battery_icon(pct: Option<u8>, warn: bool) -> HICON {
    if pct.is_none() {
        let logo = logo_icon();
        if !logo.is_null() {
            return logo;
        }
    }
    let text: Vec<u16> = match pct {
        Some(p) => p.min(100).to_string().encode_utf16().collect(),
        None => vec![0x2013],
    };
    let bg = if warn { BG_WARN } else { BG_NORMAL };
    let face = wide("Segoe UI");

    // SAFETY: tüm GDI nesneleri bu işlevde yaratılıp bırakılır; DIB belleğine yalnızca
    // GdiFlush'tan sonra, kendi boyutu (SIZE*SIZE*4 bayt) içinde erişilir.
    unsafe {
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return null_mut();
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            DeleteDC(hdc);
            return null_mut();
        }
        let old_bmp = SelectObject(hdc, color);
        // Dilim yalnızca bu blokta yaşar; GDI çizimleri sırasında canlı tutulmaz.
        {
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, (SIZE * SIZE * 4) as usize);
            for p in px.as_chunks_mut::<4>().0.iter_mut() {
                p.copy_from_slice(&[bg[2], bg[1], bg[0], 255]);
            }
        }

        // Yazı genişliği simgeye sığana dek yazı tipini küçült. Seçili yazı tipi asla silinmez:
        // (yazı tipi, DC'nin önceki yazı tipi) birlikte döner.
        let mut height = 28;
        let (font, old_font) = loop {
            let f = CreateFontW(
                -height,
                0,
                0,
                0,
                FW_BOLD as i32,
                0,
                0,
                0,
                1,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                FF_DONTCARE as u32,
                face.as_ptr(),
            );
            if f.is_null() {
                break (null_mut(), null_mut());
            }
            let old = SelectObject(hdc, f);
            let mut sz = zeroed();
            GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32, &mut sz);
            if sz.cx <= SIZE || height <= 10 {
                break (f, old);
            }
            SelectObject(hdc, old);
            DeleteObject(f);
            height -= 2;
        };
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, 0x00FF_FFFF);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: SIZE,
            bottom: SIZE,
        };
        DrawTextW(
            hdc,
            text.as_ptr(),
            text.len() as i32,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !font.is_null() {
            SelectObject(hdc, old_font);
            DeleteObject(font);
        }
        GdiFlush();
        // GDI yazı piksellerinde alfa baytını sıfırlar: simge tamamen opak olsun.
        {
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, (SIZE * SIZE * 4) as usize);
            for p in px.as_chunks_mut::<4>().0.iter_mut() {
                p[3] = 255;
            }
        }
        // Bit eşlem CreateIconIndirect'ten önce DC'den çıkarılır.
        SelectObject(hdc, old_bmp);

        let mask_bits = [0u8; (SIZE * SIZE / 8) as usize];
        let mask = CreateBitmap(SIZE, SIZE, 1, 1, mask_bits.as_ptr() as *const _);
        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = if mask.is_null() {
            null_mut()
        } else {
            CreateIconIndirect(&info)
        };
        if !mask.is_null() {
            DeleteObject(mask);
        }
        DeleteObject(color);
        DeleteDC(hdc);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn icon_with_percentage_is_valid() {
        let h = battery_icon(Some(86), false);
        assert!(!h.is_null());
        // SAFETY: h yukarıda yaratıldı ve başka yerde bırakılmadı.
        assert_ne!(unsafe { DestroyIcon(h) }, 0);
    }

    #[test]
    fn icon_without_percentage_is_valid() {
        let h = battery_icon(None, true);
        assert!(!h.is_null());
        // SAFETY: h yukarıda yaratıldı ve başka yerde bırakılmadı.
        assert_ne!(unsafe { DestroyIcon(h) }, 0);
    }

    #[test]
    fn logo_is_embedded_and_each_load_is_owned() {
        let a = logo_icon();
        let b = logo_icon();
        assert!(!a.is_null() && !b.is_null());
        assert_ne!(a, b, "paylaşılan simge yok edilemez");
        // SAFETY: ikisi de yukarıda yüklendi ve başka yerde bırakılmadı.
        unsafe {
            assert_ne!(DestroyIcon(a), 0);
            assert_ne!(DestroyIcon(b), 0);
        }
    }

    #[test]
    fn icon_with_three_digits_is_valid() {
        let h = battery_icon(Some(100), false);
        assert!(!h.is_null());
        // SAFETY: h yukarıda yaratıldı ve başka yerde bırakılmadı.
        assert_ne!(unsafe { DestroyIcon(h) }, 0);
    }
}
