//! Kurulum ve kaldırma sihirbazı (`SetupWindow` / `SetupState`).
//! Yalnız kurulum/kaldırma sürecinde kullanılır; arka plan süreci bu modüle hiç girmez.

use crate::install::{
    self, Existing, InstallOptions, Phase, SetupMode, UPhase, UninstallOptions,
};
use crate::ui::{SetupState, SetupWindow, Theme};
use apex_hid::guard;
use slint::winit_030::WinitWindowAccessor;
use slint::{CloseRequestResponse, ComponentHandle, Weak};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DRY_STEP_DELAY: Duration = Duration::from_millis(400);
const DRIVER_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// İlerleme sayfasındayken pencere kapatılamaz; diğer tüm sayfalarda izin verilir.
fn close_allowed(mode: i32, page: i32) -> bool {
    match mode {
        0 => page != 2,
        1 => page != 1,
        _ => true,
    }
}

/// Kurulum klasörü silme komutu yalnız gerçek kaldırmada ve program kayıtları silindiyse çalışır.
fn should_schedule_dir_cleanup(mode: SetupMode, records_removed: bool) -> bool {
    matches!(mode, SetupMode::Uninstall { dry: None, .. }) && records_removed
}

/// Kurulum ya da kaldırma sihirbazı penceresini çalıştırır.
/// Yalnız pencere oluşturulamaz/gösterilemezse `Err` döner (gerçek kipte MessageBox yedeği için).
pub(crate) fn run(mode: SetupMode, source: &Path) -> Result<(), String> {
    if matches!(mode, SetupMode::Uninstall { dry: None, .. }) {
        // Çalışma dizini kurulum klasörüyse bırakılır ki kapanışta klasör silinebilsin.
        let _ = std::env::set_current_dir(std::env::temp_dir());
    }

    let win = SetupWindow::new().map_err(|e| match crate::i18n::locale() {
        crate::i18n::Locale::En => format!("Could not open setup window: {e}"),
        crate::i18n::Locale::ZhCn => format!("无法打开安装向导窗口：{e}"),
        crate::i18n::Locale::Tr => format!("Kurulum penceresi açılamadı: {e}"),
    })?;
    let loc = crate::i18n::locale();
    let _ = slint::select_bundled_translation(loc.slint_code());
    crate::ui::apply_fonts_for(&win.global::<Theme>(), loc);
    crate::ui::pencere_simgesi(&win);
    disable_resize(&win);

    #[cfg(debug_assertions)]
    {
        let args: Vec<String> = std::env::args().collect();
        let opts = crate::ui::devopts::parse(&args);
        if let Some(dark) = opts.dark {
            win.global::<Theme>()
                .set_force_scheme(if dark { 2 } else { 1 });
        }
    }

    let s = win.global::<SetupState>();
    s.set_version(env!("CARGO_PKG_VERSION").into());

    let driver_timer = slint::Timer::default();
    match mode {
        SetupMode::Install { .. } => {
            s.set_mode(0);
            s.set_page(0);
            s.set_opt_open(true);
            match install::detect() {
                Ok(d) => {
                    s.set_install_dir(d.dir.display().to_string().into());
                    s.set_opt_autostart(d.options.autostart);
                    s.set_opt_start_menu(d.options.start_menu);
                    s.set_opt_desktop(d.options.desktop);
                    match d.existing {
                        Existing::Fresh => s.set_update(false),
                        Existing::Update { from } => {
                            s.set_update(true);
                            s.set_update_text(
                                install::update_text(from.as_deref(), env!("CARGO_PKG_VERSION"))
                                    .into(),
                            );
                        }
                    }
                }
                Err(_) => {
                    s.set_install_dir(r"%LOCALAPPDATA%\Programs\ApexPanel".into());
                    s.set_opt_autostart(true);
                    s.set_opt_start_menu(true);
                    s.set_opt_desktop(false);
                    s.set_update(false);
                }
            }
            refresh_driver(&s);
            let weak = win.as_weak();
            driver_timer.start(slint::TimerMode::Repeated, DRIVER_POLL_INTERVAL, move || {
                let Some(w) = weak.upgrade() else { return };
                let s = w.global::<SetupState>();
                if s.get_mode() == 0 && s.get_page() == 0 {
                    refresh_driver(&s);
                }
            });
        }
        SetupMode::Uninstall { from_settings, .. } => {
            s.set_mode(1);
            s.set_page(0);
            s.set_from_settings(from_settings);
            s.set_opt_delete_settings(false);
        }
    }

    let working = Arc::new(AtomicBool::new(false));
    let installed_target: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let records_removed = Arc::new(AtomicBool::new(false));
    let source = source.to_path_buf();

    // Kapatma düğmesi (X) ilerleme sayfasında engellenir.
    let weak = win.as_weak();
    win.window().on_close_requested(move || {
        let Some(w) = weak.upgrade() else {
            return CloseRequestResponse::HideWindow;
        };
        let s = w.global::<SetupState>();
        if close_allowed(s.get_mode(), s.get_page()) {
            CloseRequestResponse::HideWindow
        } else {
            CloseRequestResponse::KeepWindowShown
        }
    });

    // İptal / Vazgeç / hata sayfasındaki Kapat.
    let weak = win.as_weak();
    s.on_cancel(move || {
        let Some(w) = weak.upgrade() else { return };
        let s = w.global::<SetupState>();
        if close_allowed(s.get_mode(), s.get_page()) {
            let _ = w.hide();
        }
    });

    // Bitir / bitti sayfasındaki Kapat.
    let weak = win.as_weak();
    let target_finish = installed_target.clone();
    s.on_finish(move || {
        let Some(w) = weak.upgrade() else { return };
        let s = w.global::<SetupState>();
        if !close_allowed(s.get_mode(), s.get_page()) {
            return;
        }
        if matches!(mode, SetupMode::Install { dry: None }) && s.get_opt_open() {
            if let Some(exe) = target_finish.lock().ok().and_then(|g| g.clone()) {
                let _ = install::open_settings(&exe);
            }
        }
        let _ = w.hide();
    });

    // Orijinal sürücü arka plan sürecini (`iot_driver`) kapat.
    let weak = win.as_weak();
    s.on_kill_driver(move || {
        let Some(w) = weak.upgrade() else { return };
        let s = w.global::<SetupState>();
        match guard::terminate_helpers() {
            Ok(()) => s.set_driver_error("".into()),
            Err(e) => s.set_driver_error(crate::hub::kill_error_text(e).into()),
        }
        refresh_driver(&s);
    });

    // Başlat ("Kur" / "Kaldır") ve "Yeniden dene" aynı iş akışını tetikler.
    {
        let weak = win.as_weak();
        let source = source.clone();
        let working = working.clone();
        let target = installed_target.clone();
        let removed = records_removed.clone();
        s.on_start(move || {
            launch_work(&weak, mode, &source, &working, &target, &removed);
        });
    }
    {
        let weak = win.as_weak();
        let source = source.clone();
        let working = working.clone();
        let target = installed_target.clone();
        let removed = records_removed.clone();
        s.on_retry(move || {
            launch_work(&weak, mode, &source, &working, &target, &removed);
        });
    }

    win.show().map_err(|e| match crate::i18n::locale() {
        crate::i18n::Locale::En => format!("Could not show setup window: {e}"),
        crate::i18n::Locale::ZhCn => format!("无法显示安装向导窗口：{e}"),
        crate::i18n::Locale::Tr => format!("Kurulum penceresi gösterilemedi: {e}"),
    })?;
    let _ = slint::run_event_loop();
    let _ = win.hide();
    drop(driver_timer);

    // Kaldırma program kayıtlarını sildiyse, kurulum klasörünü kapanırken bir kez temizle.
    if should_schedule_dir_cleanup(mode, records_removed.load(Ordering::Relaxed)) {
        let _ = install::remove_install_dir_later();
    }
    Ok(())
}

/// Pencerenin yeniden boyutlandırılmasını (büyütme düğmesi dahil) kapatır.
fn disable_resize(win: &SetupWindow) {
    let weak = win.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(win) = weak.upgrade() else { return };
        if let Ok(w) = win.window().winit_window().await {
            w.set_resizable(false);
        }
    });
}

fn refresh_driver(s: &SetupState<'_>) {
    let running = guard::original_driver_running();
    let leftover = running && guard::leftover_helper_only();
    s.set_driver_running(running);
    s.set_driver_leftover(leftover);
    if !running {
        s.set_driver_error("".into());
    }
}

fn launch_work(
    weak: &Weak<SetupWindow>,
    mode: SetupMode,
    source: &Path,
    working: &Arc<AtomicBool>,
    installed_target: &Arc<Mutex<Option<PathBuf>>>,
    records_removed: &Arc<AtomicBool>,
) {
    let Some(w) = weak.upgrade() else { return };
    if working.swap(true, Ordering::AcqRel) {
        return;
    }

    let s = w.global::<SetupState>();
    s.set_error_text("".into());
    s.set_progress(0.0);

    match mode {
        SetupMode::Install { dry } => {
            let opts = InstallOptions {
                autostart: s.get_opt_autostart(),
                start_menu: s.get_opt_start_menu(),
                desktop: s.get_opt_desktop(),
            };
            s.set_step_text(Phase::Closing.text().into());
            s.set_page(2);

            let weak_t = weak.clone();
            let source = source.to_path_buf();
            let working_t = working.clone();
            let target_t = installed_target.clone();
            std::thread::spawn(move || {
                let weak_p = weak_t.clone();
                let report = move |p: Phase| {
                    let weak_i = weak_p.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak_i.upgrade() {
                            let s = w.global::<SetupState>();
                            s.set_step_text(p.text().into());
                            s.set_progress(f32::from(p.percent()) / 100.0);
                        }
                    });
                };
                let res = match dry {
                    None => install::install_with(&source, &opts, &report),
                    Some(fail) => dry_install(fail, &report),
                };
                if let (None, Ok(path)) = (dry, &res) {
                    if let Ok(mut slot) = target_t.lock() {
                        *slot = Some(path.clone());
                    }
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_t.upgrade() {
                        let s = w.global::<SetupState>();
                        match res {
                            Ok(_) => {
                                s.set_progress(1.0);
                                s.set_page(3);
                            }
                            Err(msg) => {
                                s.set_error_text(msg.into());
                                s.set_page(4);
                            }
                        }
                    }
                    working_t.store(false, Ordering::Release);
                });
            });
        }
        SetupMode::Uninstall { dry, .. } => {
            let opts = UninstallOptions {
                delete_settings: s.get_opt_delete_settings(),
            };
            s.set_step_text(UPhase::Closing.text().into());
            s.set_page(1);

            let weak_t = weak.clone();
            let working_t = working.clone();
            let removed_t = records_removed.clone();
            std::thread::spawn(move || {
                let is_real = dry.is_none();
                let weak_p = weak_t.clone();
                let removed_p = removed_t.clone();
                let report = move |p: UPhase| {
                    if is_real && p == UPhase::Files {
                        removed_p.store(true, Ordering::Relaxed);
                    }
                    let weak_i = weak_p.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak_i.upgrade() {
                            let s = w.global::<SetupState>();
                            s.set_step_text(p.text().into());
                            s.set_progress(f32::from(p.percent()) / 100.0);
                        }
                    });
                };
                let res = match dry {
                    None => install::uninstall_with(&opts, &report),
                    Some(fail) => dry_uninstall(fail, &report),
                };
                if is_real && res.is_ok() {
                    removed_t.store(true, Ordering::Relaxed);
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_t.upgrade() {
                        let s = w.global::<SetupState>();
                        match res {
                            Ok(()) => {
                                s.set_progress(1.0);
                                s.set_page(2);
                            }
                            Err(msg) => {
                                s.set_error_text(msg.into());
                                s.set_page(3);
                            }
                        }
                    }
                    working_t.store(false, Ordering::Release);
                });
            });
        }
    }
}

fn dry_install(fail: bool, progress: &dyn Fn(Phase)) -> Result<PathBuf, String> {
    for p in [
        Phase::Closing,
        Phase::Copying,
        Phase::Shortcuts,
        Phase::Registering,
    ] {
        progress(p);
        std::thread::sleep(DRY_STEP_DELAY);
    }
    if fail {
        Err("Program kopyalanamadı: deneme hatası (hata 32)".into())
    } else {
        Ok(PathBuf::new())
    }
}

fn dry_uninstall(fail: bool, progress: &dyn Fn(UPhase)) -> Result<(), String> {
    for p in [UPhase::Closing, UPhase::Shortcuts, UPhase::Files] {
        progress(p);
        std::thread::sleep(DRY_STEP_DELAY);
    }
    if fail {
        Err("Program dosyaları kaldırılamadı: deneme hatası (hata 32)".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::SetupMode;

    #[test]
    fn close_blocked_only_while_working() {
        assert!(
            close_allowed(0, 0)
                && close_allowed(0, 1)
                && close_allowed(0, 3)
                && close_allowed(0, 4)
        );
        assert!(!close_allowed(0, 2));
        assert!(
            close_allowed(1, 0)
                && !close_allowed(1, 1)
                && close_allowed(1, 2)
                && close_allowed(1, 3)
        );
    }

    #[test]
    fn dir_cleanup_only_on_real_uninstall_after_records_removed() {
        assert!(!should_schedule_dir_cleanup(
            SetupMode::Install { dry: None },
            true
        ));
        assert!(!should_schedule_dir_cleanup(
            SetupMode::Install { dry: Some(false) },
            true
        ));
        assert!(!should_schedule_dir_cleanup(
            SetupMode::Uninstall {
                from_settings: false,
                dry: Some(false),
            },
            true
        ));
        assert!(!should_schedule_dir_cleanup(
            SetupMode::Uninstall {
                from_settings: true,
                dry: Some(true),
            },
            true
        ));
        assert!(!should_schedule_dir_cleanup(
            SetupMode::Uninstall {
                from_settings: false,
                dry: None,
            },
            false
        ));
        assert!(should_schedule_dir_cleanup(
            SetupMode::Uninstall {
                from_settings: false,
                dry: None,
            },
            true
        ));
        assert!(should_schedule_dir_cleanup(
            SetupMode::Uninstall {
                from_settings: true,
                dry: None,
            },
            true
        ));
    }
}
