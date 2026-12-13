//! Ayar penceresi (`apexpanel.exe --ui`): arka plan parçasından ayrı, Slint tabanlı süreç.
//! Arka plan parçası bu modüle hiç dokunmaz; pencere kapanınca süreç biter.

#[allow(dead_code)]
mod bridge;
#[allow(dead_code)]
mod client;

use std::ptr::null;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

slint::include_modules!();

/// Pencere başlığı; ikinci örnek var olan pencereyi bu başlıkla bulur.
/// Arka plan parçasının gizli pencere başlığı "ApexPanelHub" olduğundan çakışmaz.
const PENCERE_BASLIGI: &str = "ApexPanel";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ayar penceresini çalıştırır; çıkış kodunu döndürür.
pub fn run() -> i32 {
    let name = wide("Local\\ApexPanel-Ayar");
    // SAFETY: ad sıfır sonlandırmalı; tutamaç süreç sonuna dek bilerek açık tutulur.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    // SAFETY: CreateMutexW'den hemen sonra çağrılır.
    if handle.is_null() {
        return 1;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        one_getir();
        return 0;
    }

    let pencere = match AppWindow::new() {
        Ok(p) => p,
        Err(_) => return 1,
    };
    if pencere.run().is_err() {
        return 1;
    }
    0
}

/// Çalışan ayar penceresini bulup öne getirir.
fn one_getir() {
    let baslik = wide(PENCERE_BASLIGI);
    // SAFETY: başlık sıfır sonlandırmalı; dönen tutamaç yalnızca bu çağrılarda kullanılır.
    unsafe {
        let hwnd = FindWindowW(null(), baslik.as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
}
