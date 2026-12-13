//! Öne gelen pencere takibi: olay kancası yalnızca hub'a bir zamanlayıcı kurar.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SetTimer, EVENT_SYSTEM_FOREGROUND,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

/// Hub penceresindeki "öne gelen değişti, gecikme dolunca bak" zamanlayıcısı.
pub const ID_SWITCH: usize = 1;

static HUB: AtomicIsize = AtomicIsize::new(0);
static DELAY_MS: AtomicU32 = AtomicU32::new(1000);

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let hub = HUB.load(Ordering::Relaxed) as HWND;
    if !hub.is_null() {
        // SAFETY: aynı ZAMANLAYICI kimliğiyle yeniden kurmak süreyi sıfırlar.
        unsafe {
            SetTimer(hub, ID_SWITCH, DELAY_MS.load(Ordering::Relaxed), None);
        }
    }
}

/// Kancayı kurar; geri çağrı bu (hub) iş parçacığının ileti döngüsünde çalışır.
pub fn install(hub: HWND, delay_ms: u32) -> HWINEVENTHOOK {
    HUB.store(hub as isize, Ordering::Relaxed);
    DELAY_MS.store(delay_ms, Ordering::Relaxed);
    // SAFETY: geri çağrı 'static bir işlevdir; dış süreç olayları ileti döngüsü üzerinden gelir.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

/// Gecikmeyi günceller; bir sonraki öne gelme olayında geçerli olur.
pub fn set_delay(delay_ms: u32) {
    DELAY_MS.store(delay_ms, Ordering::Relaxed);
}

pub fn uninstall(hook: HWINEVENTHOOK) {
    HUB.store(0, Ordering::Relaxed);
    if !hook.is_null() {
        // SAFETY: hook install'dan döndü ve bir kez bırakılır.
        unsafe {
            UnhookWinEvent(hook);
        }
    }
}

/// Dosya yolundan yalnızca dosya adı.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Öne gelen pencerenin süreç exe dosya adı (örn. `valorant.exe`); okunamazsa None.
pub fn foreground_exe() -> Option<String> {
    // SAFETY: tutamaç açıldıktan sonra her yolda kapatılır; tampon 1024 birimdir ve
    // `len` o boyutu aşmaz.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Some(file_name(&full).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_strips_directories() {
        assert_eq!(file_name(r"C:\Oyun\valorant.exe"), "valorant.exe");
        assert_eq!(file_name("a.exe"), "a.exe");
    }
}
