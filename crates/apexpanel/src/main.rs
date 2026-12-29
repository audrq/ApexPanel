#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod config;
mod device;
mod events;
mod foreground;
mod hub;
mod i18n;
mod icon;
mod install;
mod ipc;
mod logic;
mod osd;
mod pipe;
mod screen_store;
mod setup;
mod tray;
mod ui;
mod winfront;

use std::ptr::null;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

pub(crate) const ARKA_KILIDI: &str = "Local\\ApexPanel-Arka";

/// Yalnızca Windows oturum açılışında (`--autostart`) ve sessiz başlatma kapalıyken ayar penceresi
/// bir kez kendiliğinden açılır; kurulum ya da yalın arka plan başlatmalarında asla açılmaz.
pub(crate) fn should_open_ui_on_hub_start(args: &[String], autostart_silent: bool) -> bool {
    args.iter().any(|a| a == autostart::AUTOSTART_ARG) && !autostart_silent
}

/// Fareden ilk profil okuması yalnızca hiç kayıtlı profil yokken istenir; içi dolu `profiles`
/// listesinde `default_profile` boş bırakılmışsa (ör. içe aktarılmış/yeni yerel profil) yeniden okunmaz.
pub(crate) fn needs_initial_profile(cfg: &config::Config) -> bool {
    cfg.profiles.is_empty()
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Geçici tanı: OSD'yi "1600 DPI" ve 4/6 nokta ile gösterir, 3 sn sonra çıkar.
#[cfg(debug_assertions)]
fn osd_test() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, SetTimer, TranslateMessage, MSG, WM_TIMER,
    };
    let cfg = config::OsdCfg {
        duration_ms: 3000,
        ..Default::default()
    };
    osd::show_stages("1600 DPI", &[400, 800, 1200, 1600, 2400, 3200], 3, &cfg);
    // SAFETY: yerel MSG ile standart ileti döngüsü; iş parçacığı zamanlayıcısı 3,5 sn sonra bitirir.
    unsafe {
        SetTimer(std::ptr::null_mut(), 0, 3500, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_TIMER && msg.hwnd.is_null() {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    osd::destroy();
}

fn main() {
    // SAFETY: süreç başında, hiçbir pencere yaratılmadan çağrılır; başarısızlık zararsızdır.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Kurulum/kaldırma tek örnek kilidinden önce.
    if install::handle() {
        return;
    }

    let args: Vec<String> = std::env::args().skip(1).collect();

    // Ayar penceresi ayrı süreçtir; arka plan parçası Slint'e dokunmaz.
    if args.iter().any(|a| a == "--ui") {
        std::process::exit(ui::run());
    }

    #[cfg(debug_assertions)]
    if args.iter().any(|a| a == "--osd-test") {
        osd_test();
        return;
    }

    let name = wide(ARKA_KILIDI);
    // SAFETY: ad sıfır sonlandırmalı; tutamaç süreç sonuna dek bilerek açık tutulur.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    // SAFETY: CreateMutexW'den hemen sonra çağrılır.
    if handle.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    let path = config::app_dir().join("config.toml");
    let (cfg, outcome) = config::Config::load(&path);
    i18n::set_global_locale(cfg.language.resolve());
    let exe = std::env::current_exe().unwrap_or_default();
    // Bozuk ayar dosyasında varsayılan değerler kayıt defterine yansıtılmaz.
    if !exe.as_os_str().is_empty() && !matches!(outcome, config::LoadOutcome::Broken(_)) {
        let _ = autostart::sync(cfg.autostart, &exe);
    }
    let open_ui = should_open_ui_on_hub_start(&args, cfg.autostart_silent);
    let init = device::WorkerInit {
        backup_path: cfg.backup_path.clone(),
        need_first_profile: needs_initial_profile(&cfg),
        wired_write: cfg.wired_write,
    };
    hub::run(cfg, path, outcome, exe, open_ui, move |sink| {
        Some(device::spawn(sink, init))
    });
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn launch_matrix_opens_ui_only_for_non_silent_autostart() {
        let login = vec!["--autostart".to_string()];
        let bare: Vec<String> = Vec::new();
        assert!(!should_open_ui_on_hub_start(&login, true));
        assert!(should_open_ui_on_hub_start(&login, false));
        assert!(!should_open_ui_on_hub_start(&bare, true));
        assert!(!should_open_ui_on_hub_start(&bare, false));
    }
}
