//! DPI göstergesi (OSD): tıklanamaz, odak almaz, yarı saydam koyu zeminli üstte duran pencere.
//!
//! Pencere bir kez yaratılıp gizlenip yeniden kullanılır. 32 bit DIB yalnızca çizim sırasında
//! yaşar; `UpdateLayeredWindow` içeriği kopyaladıktan sonra hemen bırakılır.

use crate::config::{OsdCfg, OsdPosition};
use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, Ellipse, GdiFlush, GetMonitorInfoW, GetTextExtentPoint32W,
    MonitorFromWindow, RoundRect, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, FF_DONTCARE, FW_BOLD, FW_NORMAL, HDC, HFONT,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PS_NULL, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, KillTimer, RegisterClassW, SetTimer,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const TIMER_HIDE: usize = 1;
/// Zemin rengi (RGB) ve yarı saydamlığı (~%80).
const BG: u32 = 24;
const BG_ALPHA: u32 = 204;
const DOT_ACTIVE: u32 = 0x00FF_FFFF;
const DOT_IDLE: u32 = 0x0068_6868;
const DOT_DISABLED: u32 = 0x0034_3434;

thread_local! {
    static WINDOW: Cell<isize> = const { Cell::new(0) };
}

use crate::wide;

/// Fiziksel DPI yuvalarının nokta renkleri: etkin yuva beyaz, öteki açık yuvalar gri, `0` boşluklar soluk.
pub fn dot_colors(stages: &[u32], active: u8) -> Vec<u32> {
    stages
        .iter()
        .enumerate()
        .map(|(i, &dpi)| {
            if dpi == 0 {
                DOT_DISABLED
            } else if i == usize::from(active) {
                DOT_ACTIVE
            } else {
                DOT_IDLE
            }
        })
        .collect()
}

fn px(pt: i32, dpi: u32) -> i32 {
    (pt as i64 * dpi as i64 / 72) as i32
}

/// Ekran piksellerine ölçekli boyut (96 dpi = 1.0).
fn scaled(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wp == TIMER_HIDE {
        // SAFETY: hwnd bu pencerenin kendisidir.
        unsafe {
            KillTimer(hwnd, TIMER_HIDE);
            ShowWindow(hwnd, SW_HIDE);
        }
        return 0;
    }
    // SAFETY: iletiyi olduğu gibi varsayılan işleyiciye aktarır.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn ensure_window() -> HWND {
    let cur = WINDOW.with(|w| w.get());
    if cur != 0 {
        return cur as HWND;
    }
    let class = wide("ApexPanelOsd");
    // SAFETY: sınıf adı sıfır sonlandırmalı ve çağrı süresince yaşar; pencere ana iş
    // parçacığında yaratılır, wndproc yalnızca kendi penceresine dokunur.
    let hwnd = unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            class.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    WINDOW.with(|w| w.set(hwnd as isize));
    hwnd
}

fn font(pt: i32, bold: bool, dpi: u32) -> HFONT {
    let family = match crate::i18n::locale() {
        crate::i18n::Locale::ZhCn => "Microsoft YaHei UI",
        crate::i18n::Locale::En | crate::i18n::Locale::Tr => "Segoe UI",
    };
    let face = wide(family);
    // SAFETY: face sıfır sonlandırmalı ve çağrı süresince yaşar.
    unsafe {
        CreateFontW(
            -px(pt, dpi),
            0,
            0,
            0,
            if bold { FW_BOLD } else { FW_NORMAL } as i32,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            FF_DONTCARE as u32,
            face.as_ptr(),
        )
    }
}

fn text_size(hdc: HDC, s: &[u16]) -> SIZE {
    // SAFETY: SIZE düz veridir; s uzunluğu doğru verilir.
    unsafe {
        let mut sz: SIZE = zeroed();
        GetTextExtentPoint32W(hdc, s.as_ptr(), s.len() as i32, &mut sz);
        sz
    }
}

/// Öne gelen pencerenin monitörünün çalışma alanı ve etkin DPI'sı.
fn target_monitor() -> (RECT, u32) {
    // SAFETY: MONITORINFO cbSize ile başlatılır; null pencere birincil monitöre düşer.
    unsafe {
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            rc = mi.rcWork;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 || dx == 0 {
            dx = 96;
        }
        (rc, dx)
    }
}

/// `text` birden çok satır olabilir (`\n`): son satır büyük kalın DPI satırıdır, öncekiler küçüktür.
/// Fiziksel yuvalar (`stages`) sıralarını korur; kapalı (`0`) yuvalar soluk gösterilir.
pub fn show_stages(text: &str, stages: &[u32], active: u8, cfg: &OsdCfg) {
    show_with_colors(text, &dot_colors(stages, active), cfg);
}

pub fn show(text: &str, dots: Option<(u8, u8)>, cfg: &OsdCfg) {
    let colors = match dots {
        Some((active, n)) => (0..n)
            .map(|i| if i == active { DOT_ACTIVE } else { DOT_IDLE })
            .collect(),
        None => Vec::new(),
    };
    show_with_colors(text, &colors, cfg);
}

fn show_with_colors(text: &str, dot_cols: &[u32], cfg: &OsdCfg) {
    if !cfg.enabled {
        return;
    }
    let hwnd = ensure_window();
    if hwnd.is_null() {
        return;
    }
    let (work, dpi) = target_monitor();
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;

    let lines: Vec<Vec<u16>> = text
        .split('\n')
        .map(|l| l.encode_utf16().collect())
        .collect();
    let pad = scaled(22, dpi);
    let gap = scaled(8, dpi);
    let dot_d = scaled(10, dpi);
    let dot_gap = scaled(9, dpi);
    let n_dots = dot_cols.len() as i32;

    // SAFETY: tüm GDI nesneleri bu işlevde yaratılıp bırakılır; DIB belleğine yalnızca
    // GdiFlush'tan sonra, kendi boyutu (w*h*4 bayt) içinde erişilir.
    unsafe {
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return;
        }
        let big = font(28, true, dpi);
        let small = font(14, false, dpi);
        let last = lines.len() - 1;

        // Ölçüm.
        let mut sizes = Vec::with_capacity(lines.len());
        for (i, l) in lines.iter().enumerate() {
            let old = SelectObject(hdc, if i == last { big } else { small });
            sizes.push(text_size(hdc, l));
            SelectObject(hdc, old);
        }
        let dots_w = if n_dots > 0 {
            n_dots * dot_d + (n_dots - 1) * dot_gap
        } else {
            0
        };
        let content_w = sizes.iter().map(|s| s.cx).max().unwrap_or(0).max(dots_w);
        let w = (content_w + 2 * pad)
            .max(scaled(200, dpi))
            .min(work_w.max(1));
        let mut h = 2 * pad + sizes.iter().map(|s| s.cy).sum::<i32>();
        if n_dots > 0 {
            h += gap + dot_d;
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            DeleteObject(big);
            DeleteObject(small);
            DeleteDC(hdc);
            return;
        }
        let old_bmp = SelectObject(hdc, dib);
        // Dilim yalnızca bu satırda yaşar; GDI çizimleri sırasında canlı tutulmaz.
        std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize).fill(0);

        // Zemin: yuvarlak köşeli dikdörtgen.
        let bg_brush = CreateSolidBrush(BG | (BG << 8) | (BG << 16));
        let no_pen = CreatePen(PS_NULL, 0, 0);
        let old_brush = SelectObject(hdc, bg_brush);
        let old_pen = SelectObject(hdc, no_pen);
        let r = scaled(18, dpi);
        RoundRect(hdc, 0, 0, w + 1, h + 1, r, r);

        // Metin satırları.
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, 0x00FF_FFFF);
        let mut y = pad;
        for (i, l) in lines.iter().enumerate() {
            let old = SelectObject(hdc, if i == last { big } else { small });
            let mut rc = RECT {
                left: 0,
                top: y,
                right: w,
                bottom: y + sizes[i].cy,
            };
            DrawTextW(
                hdc,
                l.as_ptr(),
                l.len() as i32,
                &mut rc,
                DT_CENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(hdc, old);
            y += sizes[i].cy;
        }

        // Kademe noktaları: etkin olan dolu beyaz, açık olan gri, kapalı (0) yuva soluk.
        if !dot_cols.is_empty() {
            y += gap;
            let mut x = (w - dots_w) / 2;
            for &col in dot_cols {
                let b = CreateSolidBrush(col);
                let prev = SelectObject(hdc, b);
                Ellipse(hdc, x, y, x + dot_d, y + dot_d);
                SelectObject(hdc, prev);
                DeleteObject(b);
                x += dot_d + dot_gap;
            }
        }
        GdiFlush();
        // GDI çizimleri bitti: bellek için yeni dilim.
        let buf = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);

        // GDI alfa baytını yazmaz: çizilmeyen (rgb=0) piksel şeffaf; çizilenin alfası parlaklığa
        // göre (zemin ~%80, yazı/nokta tam opak) belirlenir ve önceden çarpılır.
        for p in buf.as_chunks_mut::<4>().0.iter_mut() {
            if p[0] | p[1] | p[2] == 0 {
                continue;
            }
            let lum = p[0].max(p[1]).max(p[2]) as u32;
            let cov = lum.saturating_sub(BG).min(255 - BG) * 255 / (255 - BG);
            let a = BG_ALPHA + (255 - BG_ALPHA) * cov / 255;
            for c in &mut p[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
            p[3] = a as u8;
        }

        // Konum.
        let x = work.left + (work_w - w) / 2;
        let y = match cfg.position {
            OsdPosition::BottomCenter => work.bottom - work_h / 10 - h,
            OsdPosition::TopCenter => work.top + work_h / 10,
            OsdPosition::Center => work.top + (work_h - h) / 2,
        };
        let dst = POINT { x, y };
        let src = POINT { x: 0, y: 0 };
        let size = SIZE { cx: w, cy: h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &dst,
            &size,
            hdc,
            &src,
            0,
            &blend,
            ULW_ALPHA,
        );
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        // Yeniden çağrıda süre baştan başlar.
        SetTimer(hwnd, TIMER_HIDE, cfg.duration_ms, None);

        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_bmp);
        DeleteObject(bg_brush);
        DeleteObject(no_pen);
        DeleteObject(dib);
        DeleteObject(big);
        DeleteObject(small);
        DeleteDC(hdc);
    }
}

/// Çıkışta pencereyi kaldırır.
pub fn destroy() {
    let h = WINDOW.with(|w| w.replace(0));
    if h != 0 {
        // SAFETY: pencere bu iş parçacığında yaratılmıştı.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(h as HWND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_helpers() {
        assert_eq!(scaled(100, 96), 100);
        assert_eq!(scaled(100, 144), 150);
        assert_eq!(px(28, 96), 37);
    }

    #[test]
    fn sparse_stage_dots_preserve_physical_positions() {
        let cols = dot_colors(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
        assert_eq!(
            cols,
            vec![
                DOT_DISABLED,
                DOT_IDLE,
                DOT_ACTIVE,
                DOT_DISABLED,
                DOT_DISABLED,
                DOT_DISABLED,
                DOT_DISABLED,
                DOT_DISABLED,
            ]
        );
    }
}
