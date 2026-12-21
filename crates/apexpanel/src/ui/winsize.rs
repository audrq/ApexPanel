//! Pencerenin sabit 1046×552 boyutunu yalnız çalışma alanına (`rcWork`) sığmadığında küçültür.

use super::AppWindow;
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SystemParametersInfoW, SPI_GETWORKAREA, WS_CAPTION, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU,
};

/// Tasarımın varsayılan sabit istemci boyutu (mantıksal piksel).
pub(crate) const DEFAULT_WIDTH: u32 = 1046;
pub(crate) const DEFAULT_HEIGHT: u32 = 552;
/// Bozuk ya da aşırı küçük ölçümde pencerenin sıfıra çökmesini önleyen alt sınır.
const MIN_CLAMPED_WIDTH: u32 = 240;
const MIN_CLAMPED_HEIGHT: u32 = 180;

/// Monitör çalışma alanı (`rcWork`, fiziksel px), pencere çerçevesi (`dış - iç`, fiziksel px)
/// ve DPI ölçeğine göre sabit istemci boyutunu (mantıksal px) hesaplar.
///
/// Sığan ekranda tam `(1046, 552)` döner; yalnız taşan eksen(ler) çalışma alanına sığacak
/// biçimde küçültülür.
pub(crate) fn fit_fixed_size(
    work_phys: (i32, i32),
    frame_phys: (i32, i32),
    scale: f64,
) -> (u32, u32) {
    if !scale.is_finite() || scale <= 0.0 || work_phys.0 <= 0 || work_phys.1 <= 0 {
        return (DEFAULT_WIDTH, DEFAULT_HEIGHT);
    }
    let avail_phys_w = work_phys.0.saturating_sub(frame_phys.0.max(0)).max(0);
    let avail_phys_h = work_phys.1.saturating_sub(frame_phys.1.max(0)).max(0);
    let avail_log_w = (avail_phys_w as f64 / scale).floor() as u32;
    let avail_log_h = (avail_phys_h as f64 / scale).floor() as u32;
    (
        avail_log_w.clamp(MIN_CLAMPED_WIDTH, DEFAULT_WIDTH),
        avail_log_h.clamp(MIN_CLAMPED_HEIGHT, DEFAULT_HEIGHT),
    )
}

/// Dış pencere dikdörtgenini çalışma alanı (`rcWork`) içine sığdırır.
pub(crate) fn clamp_origin(
    pos: (i32, i32),
    outer: (i32, i32),
    work_min: (i32, i32),
    work_max: (i32, i32),
) -> (i32, i32) {
    let axis = |p: i32, size: i32, lo: i32, hi: i32| {
        let max_p = (hi - size.max(0)).max(lo);
        p.clamp(lo, max_p)
    };
    (
        axis(pos.0, outer.0, work_min.0, work_max.0),
        axis(pos.1, outer.1, work_min.1, work_max.1),
    )
}

fn monitor_work_area(mon: HMONITOR) -> Option<RECT> {
    // SAFETY: MONITORINFO cbSize ile başlatılır; başarısız olursa birincil çalışma alanı alınır.
    unsafe {
        if !mon.is_null() {
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                return Some(mi.rcWork);
            }
        }
        let mut rc: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut rc as *mut RECT).cast(), 0) != 0 {
            return Some(rc);
        }
    }
    None
}

fn monitor_dpi(mon: HMONITOR) -> u32 {
    if mon.is_null() {
        return 96;
    }
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: geçerli monitör tutamacı için etkin DPI sorgulanır.
    if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } == 0 && dx > 0 {
        dx
    } else {
        96
    }
}

fn frame_for_dpi(dpi: u32) -> (i32, i32) {
    let dpi = dpi.max(96);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: RECT düz veridir; sabit pencere çerçevesinin fiziksel boyutunu verir.
    if unsafe { AdjustWindowRectExForDpi(&mut rc, style, 0, 0, dpi) } != 0 {
        return (rc.right - rc.left, rc.bottom - rc.top);
    }
    let scale = dpi as f64 / 96.0;
    ((16.0 * scale).ceil() as i32, (39.0 * scale).ceil() as i32)
}

fn initial_fixed_size() -> (u32, u32) {
    // SAFETY: GetForegroundWindow ve MonitorFromWindow başarısızsa birincile düşer.
    let mon = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) };
    let Some(rc) = monitor_work_area(mon) else {
        return (DEFAULT_WIDTH, DEFAULT_HEIGHT);
    };
    let dpi = monitor_dpi(mon);
    let frame = frame_for_dpi(dpi);
    fit_fixed_size((rc.right - rc.left, rc.bottom - rc.top), frame, dpi as f64 / 96.0)
}

/// Açılışta sabit pencere boyutunu çalışma alanına sığdırır; winit penceresi oluşunca gerçek
/// monitör, ölçek ve çerçeveyle yeniden doğrular. Sığan ekranda 1046×552 hiç değişmez.
pub(crate) fn apply(pencere: &AppWindow) {
    let (w, h) = initial_fixed_size();
    if (w, h) != (DEFAULT_WIDTH, DEFAULT_HEIGHT) {
        pencere.set_fixed_width(w as f32);
        pencere.set_fixed_height(h as f32);
    }

    let zayif = pencere.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(pencere) = zayif.upgrade() else {
            return;
        };
        let Ok(win) = pencere.window().winit_window().await else {
            return;
        };
        win.set_resizable(false);

        let mon = win
            .current_monitor()
            .map(|m| m.hmonitor() as HMONITOR)
            .unwrap_or(std::ptr::null_mut());
        let Some(rc) = monitor_work_area(mon) else {
            return;
        };
        let scale = win.scale_factor();
        let outer = win.outer_size();
        let inner = win.inner_size();
        let frame = if outer.width > inner.width || outer.height > inner.height {
            (
                outer.width.saturating_sub(inner.width) as i32,
                outer.height.saturating_sub(inner.height) as i32,
            )
        } else {
            frame_for_dpi((scale * 96.0).round() as u32)
        };

        let (fit_w, fit_h) = fit_fixed_size((rc.right - rc.left, rc.bottom - rc.top), frame, scale);
        let cur_w = pencere.get_fixed_width().round() as u32;
        let cur_h = pencere.get_fixed_height().round() as u32;
        if (fit_w, fit_h) != (cur_w, cur_h) {
            pencere.set_fixed_width(fit_w as f32);
            pencere.set_fixed_height(fit_h as f32);
            pencere
                .window()
                .set_size(slint::LogicalSize::new(fit_w as f32, fit_h as f32));
        }
        if (fit_w, fit_h) != (DEFAULT_WIDTH, DEFAULT_HEIGHT) {
            if let Ok(pos) = win.outer_position() {
                let exp_w = (fit_w as f64 * scale).round() as i32 + frame.0;
                let exp_h = (fit_h as f64 * scale).round() as i32 + frame.1;
                let (nx, ny) = clamp_origin(
                    (pos.x, pos.y),
                    (exp_w, exp_h),
                    (rc.left, rc.top),
                    (rc.right, rc.bottom),
                );
                if (nx, ny) != (pos.x, pos.y) {
                    win.set_outer_position(PhysicalPosition::new(nx, ny));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{AppWindow, BatteryState, KeyRow, KeysState, ScreenState, ShellState};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
    use slint::platform::{Key, WindowEvent};
    use slint::{LogicalPosition, ModelRc, PhysicalSize, VecModel};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn fit_fixed_size_keeps_default_when_work_area_fits() {
        // 1920×1080 @ %100 (görev çubuğu 40 px)
        assert_eq!(fit_fixed_size((1920, 1040), (16, 39), 1.0), (1046, 552));
        // 1920×1080 @ %150
        assert_eq!(fit_fixed_size((1920, 1020), (24, 58), 1.5), (1046, 552));
        // 1366×768 @ %100
        assert_eq!(fit_fixed_size((1366, 728), (16, 39), 1.0), (1046, 552));
        // Tam sınırda sığma
        assert_eq!(fit_fixed_size((1062, 591), (16, 39), 1.0), (1046, 552));
    }

    #[test]
    fn fit_fixed_size_clamps_only_overflowing_axes() {
        // 1366×768 @ %150: iki eksen de taşar.
        let (w, h) = fit_fixed_size((1366, 708), (24, 58), 1.5);
        assert_eq!((w, h), (894, 433));
        assert!((w as f64 * 1.5).round() as i32 + 24 <= 1366);
        assert!((h as f64 * 1.5).round() as i32 + 58 <= 708);

        // 1366×768 @ %125: yalnız yükseklik taşar, genişlik 1046 kalır.
        let (w, h) = fit_fixed_size((1366, 718), (20, 49), 1.25);
        assert_eq!((w, h), (1046, 535));
        assert!((h as f64 * 1.25).round() as i32 + 49 <= 718);

        // 1920×1080 @ %175: yalnız yükseklik taşar.
        let (w, h) = fit_fixed_size((1920, 1010), (28, 68), 1.75);
        assert_eq!((w, h), (1046, 538));
        assert!((h as f64 * 1.75).round() as i32 + 68 <= 1010);
    }

    #[test]
    fn fit_fixed_size_handles_invalid_and_tiny_bounds() {
        assert_eq!(fit_fixed_size((0, 768), (16, 39), 1.0), (1046, 552));
        assert_eq!(fit_fixed_size((1366, -1), (16, 39), 1.0), (1046, 552));
        assert_eq!(fit_fixed_size((1366, 768), (16, 39), 0.0), (1046, 552));
        assert_eq!(fit_fixed_size((1366, 768), (16, 39), f64::NAN), (1046, 552));
        // Aşırı küçük alanda alt sınır korunur.
        assert_eq!(fit_fixed_size((200, 150), (20, 40), 1.5), (240, 180));
    }

    #[test]
    fn clamp_origin_keeps_window_inside_work_area() {
        assert_eq!(clamp_origin((50, 40), (800, 500), (0, 0), (1366, 708)), (50, 40));
        assert_eq!(clamp_origin((600, 300), (900, 500), (0, 0), (1366, 708)), (466, 208));
        assert_eq!(
            clamp_origin((-1500, -20), (800, 500), (-1366, 0), (0, 708)),
            (-1366, 0)
        );
    }

    thread_local! {
        static TEST_WIN: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    }

    struct LocalPlatform;

    impl slint::platform::Platform for LocalPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
            win.set_size(PhysicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));
            TEST_WIN.with(|w| *w.borrow_mut() = Some(win.clone()));
            Ok(win)
        }
    }

    fn init_platform() {
        let _ = slint::platform::set_platform(Box::new(LocalPlatform));
    }

    fn render(buf: &mut [Rgb565Pixel], stride: usize) {
        slint::platform::update_timers_and_animations();
        TEST_WIN.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.draw_if_needed(|renderer| {
                    renderer.render(buf, stride);
                });
            }
        });
        slint::platform::update_timers_and_animations();
    }

    fn press_key(win: &AppWindow, key: slint::SharedString, buf: &mut [Rgb565Pixel], stride: usize) {
        win.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        win.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
        render(buf, stride);
    }

    #[test]
    fn slint_clamped_window_scrolls_and_ui_accessibility_fixes_work() {
        init_platform();
        let win = AppWindow::new().unwrap();
        assert_eq!(win.get_fixed_width(), DEFAULT_WIDTH as f32);
        assert_eq!(win.get_fixed_height(), DEFAULT_HEIGHT as f32);
        win.show().unwrap();

        // --- 1. Küçültülmüş pencerede (1366×768 %150 -> 894×433) dış kaydırma çalışmalı ---
        let (cw, ch) = (894usize, 433usize);
        win.set_fixed_width(cw as f32);
        win.set_fixed_height(ch as f32);
        TEST_WIN.with(|w| {
            if let Some(sw) = w.borrow().as_ref() {
                sw.set_size(PhysicalSize::new(cw as u32, ch as u32));
            }
        });
        win.global::<ShellState>().set_page(4);
        let mut small_buf = vec![Rgb565Pixel(0); cw * ch];
        render(&mut small_buf, cw);
        let before_scroll = small_buf.clone();
        // Kenar çubuğu üzerinde dikey kaydırma: dış ScrollView içeriği kaydırmalı.
        win.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(80.0, 200.0),
            delta_x: 0.0,
            delta_y: -120.0,
        });
        render(&mut small_buf, cw);
        assert_ne!(
            before_scroll, small_buf,
            "küçültülmüş pencerede içerik kaydırılabilmeli"
        );

        // Normal 1046×552 boyutuna geri dön.
        let (w, h) = (DEFAULT_WIDTH as usize, DEFAULT_HEIGHT as usize);
        win.set_fixed_width(w as f32);
        win.set_fixed_height(h as f32);
        TEST_WIN.with(|sw| {
            if let Some(sw) = sw.borrow().as_ref() {
                sw.set_size(PhysicalSize::new(w as u32, h as u32));
            }
        });
        let mut buf = vec![Rgb565Pixel(0); w * h];
        render(&mut buf, w);

        // --- 2a. Bildirimler eşik çipleri (ChipStyle.removable): Space/Return/Delete/Backspace kaldırır ---
        win.global::<ShellState>().set_page(5);
        let bg = win.global::<BatteryState>();
        bg.set_ready(true);
        bg.set_notify(true);
        bg.set_thresholds(ModelRc::from(Rc::new(VecModel::from(vec![20, 10]))));
        let removed_th: Rc<RefCell<Vec<i32>>> = Rc::default();
        let r_th = removed_th.clone();
        bg.on_threshold_removed(move |t| r_th.borrow_mut().push(t));
        render(&mut buf, w);

        // İlk eşik çipine Tab ile ulaş (Space kaldırınca tespit edilir).
        let mut found_th_chip = false;
        for _ in 0..20 {
            press_key(&win, Key::Tab.into(), &mut buf, w);
            removed_th.borrow_mut().clear();
            press_key(&win, Key::Space.into(), &mut buf, w);
            if *removed_th.borrow() == vec![20] {
                found_th_chip = true;
                break;
            }
        }
        assert!(found_th_chip, "Bildirimler eşik çipinde Space kaldırmalı");
        removed_th.borrow_mut().clear();
        press_key(&win, Key::Return.into(), &mut buf, w);
        assert_eq!(*removed_th.borrow(), vec![20], "Return de kaldırmalı");
        removed_th.borrow_mut().clear();
        press_key(&win, Key::Delete.into(), &mut buf, w);
        assert_eq!(*removed_th.borrow(), vec![20], "Delete de kaldırmalı");
        removed_th.borrow_mut().clear();
        press_key(&win, Key::Backspace.into(), &mut buf, w);
        assert_eq!(*removed_th.borrow(), vec![20], "Backspace de kaldırmalı");

        // --- 2b. Ekran ekli çipleri (ChipStyle.overlay): Space/Return seçer, Delete/Backspace kaldırır ---
        win.global::<ShellState>().set_page(4);
        let sg = win.global::<ScreenState>();
        sg.set_ready(true);
        sg.set_has_picture(true);
        sg.set_step2_enabled(true);
        sg.set_widget_on(ModelRc::from(Rc::new(VecModel::from(vec![
            true, false, false, false, false, false,
        ]))));
        sg.set_widget_selected(ModelRc::from(Rc::new(VecModel::from(vec![false; 6]))));
        let scr_clicked: Rc<RefCell<Vec<i32>>> = Rc::default();
        let scr_removed: Rc<RefCell<Vec<i32>>> = Rc::default();
        let sc2 = scr_clicked.clone();
        let sr2 = scr_removed.clone();
        sg.on_chip_clicked(move |i| sc2.borrow_mut().push(i));
        sg.on_chip_removed(move |i| sr2.borrow_mut().push(i));
        render(&mut buf, w);

        let mut found_scr_chip = false;
        for _ in 0..30 {
            press_key(&win, Key::Tab.into(), &mut buf, w);
            scr_clicked.borrow_mut().clear();
            scr_removed.borrow_mut().clear();
            press_key(&win, Key::Space.into(), &mut buf, w);
            if *scr_clicked.borrow() == vec![0] {
                found_scr_chip = true;
                break;
            }
        }
        assert!(found_scr_chip, "Ekran ekli çipinde Space seçmeli");
        assert!(scr_removed.borrow().is_empty(), "Space kaldırmamalı");

        scr_clicked.borrow_mut().clear();
        scr_removed.borrow_mut().clear();
        press_key(&win, Key::Return.into(), &mut buf, w);
        assert_eq!(*scr_clicked.borrow(), vec![0], "Return seçmeli");
        assert!(scr_removed.borrow().is_empty(), "Return kaldırmamalı");

        scr_clicked.borrow_mut().clear();
        scr_removed.borrow_mut().clear();
        press_key(&win, Key::Delete.into(), &mut buf, w);
        assert_eq!(*scr_removed.borrow(), vec![0], "Delete kaldırmalı");
        assert!(scr_clicked.borrow().is_empty(), "Delete seçmemeli");

        scr_clicked.borrow_mut().clear();
        scr_removed.borrow_mut().clear();
        press_key(&win, Key::Backspace.into(), &mut buf, w);
        assert_eq!(*scr_removed.borrow(), vec![0], "Backspace kaldırmalı");
        assert!(scr_clicked.borrow().is_empty(), "Backspace seçmemeli");

        // --- 3. Tuşlar capture-scope: Tab durağı değil, programla odak çalışır ---
        let win_keys = AppWindow::new().unwrap();
        win_keys.show().unwrap();
        let mut kbuf = vec![Rgb565Pixel(0); w * h];
        win_keys.global::<ShellState>().set_page(2);
        win_keys.global::<ShellState>().set_connected(false);
        let kg = win_keys.global::<KeysState>();
        kg.set_ready(true);
        kg.set_use_keys(false);
        kg.set_profile_names(ModelRc::from(Rc::new(VecModel::from(vec![
            slint::SharedString::from("Varsayılan"),
        ]))));
        kg.set_kind_items(ModelRc::from(Rc::new(VecModel::from(vec![
            "Devre dışı".into(),
            "Fare".into(),
            "Tekerlek".into(),
            "DPI".into(),
            "Klavye".into(),
            "Medya".into(),
        ]))));
        kg.set_modifier_items(ModelRc::from(Rc::new(VecModel::from(vec![
            slint::SharedString::from("Yok"),
        ]))));
        render(&mut kbuf, w);

        // Odak sırası: 7 NavItem + 1 Profil ComboBox + 1 Toggle = 9 Tab durağı (capture-scope yok).
        for _ in 0..9 {
            press_key(&win_keys, Key::Tab.into(), &mut kbuf, w);
        }
        press_key(&win_keys, Key::Space.into(), &mut kbuf, w);
        assert!(
            kg.get_use_keys(),
            "capture-scope görünmez Tab durağı olsaydı 9. Tab Toggle'a ulaşamazdı"
        );

        // Klavye satırında KbdButton ile yakalama başlatınca capture-scope programla odaklanmalı.
        kg.set_rows(ModelRc::from(Rc::new(VecModel::from(vec![KeyRow {
            title: "Sol tık".into(),
            hint: "".into(),
            kind: 4,
            sub: 0,
            modifier: 0,
            other: false,
            key1: "A".into(),
            key2: "".into(),
            describe: "".into(),
        }]))));
        let wk_weak = win_keys.as_weak();
        let started = Rc::new(Cell::new(false));
        let started2 = started.clone();
        kg.on_capture_started(move |row, slot| {
            started2.set(true);
            if let Some(wk) = wk_weak.upgrade() {
                let k = wk.global::<KeysState>();
                k.set_capture_row(row);
                k.set_capture_slot(slot);
            }
        });
        let captured: Rc<RefCell<Vec<(i32, i32, String)>>> = Rc::default();
        let cap2 = captured.clone();
        kg.on_key_captured(move |r, s, t| cap2.borrow_mut().push((r, s, t.to_string())));
        let cancelled = Rc::new(Cell::new(false));
        let canc2 = cancelled.clone();
        let wk_weak2 = win_keys.as_weak();
        kg.on_capture_cancelled(move || {
            canc2.set(true);
            if let Some(wk) = wk_weak2.upgrade() {
                wk.global::<KeysState>().set_capture_row(-1);
            }
        });
        render(&mut kbuf, w);

        // Toggle'dan sonra: İşlev ComboBox -> Değiştirici ComboBox -> KbdButton (3 Tab).
        for _ in 0..3 {
            press_key(&win_keys, Key::Tab.into(), &mut kbuf, w);
        }
        press_key(&win_keys, Key::Space.into(), &mut kbuf, w);
        assert!(started.get(), "KbdButton yakalamayı başlatmalı");
        press_key(&win_keys, "k".into(), &mut kbuf, w);
        assert_eq!(
            *captured.borrow(),
            vec![(0, 0, "k".to_string())],
            "capture-scope programla odak alıp tuşu yakalamalı"
        );
        press_key(&win_keys, Key::Escape.into(), &mut kbuf, w);
        assert!(cancelled.get(), "Esc yakalamayı iptal etmeli");
    }
}
