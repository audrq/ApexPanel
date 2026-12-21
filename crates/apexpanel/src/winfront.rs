//! Ayar penceresini öne getirme: hem tepsi (hub, çocuk sürecin PID'i bilinir) hem de ikinci
//! `--ui` örneği (PID bilinmez, aynı exe'nin penceresi aranır) kullanır.

use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
    IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE, WM_CLOSE,
};

/// Üst düzey pencerenin görünürlük ve yanıt durumu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    /// Görünür pencere yok (kapalı ya da gizlenmiş).
    None,
    /// Pencere görünür ve yanıt veriyor.
    Visible,
    /// Pencere görünür ama yanıt vermiyor (`IsHungAppWindow`).
    Hung,
}

struct Search {
    title: Vec<u16>,
    pid: Option<u32>,
    exe: String,
    found: HWND,
    /// Gizlenmiş pencere de sayılsın (kapanmakta olan süreç).
    hidden: bool,
    /// Eşleşen her pencereye `WM_CLOSE` gönderilsin.
    close: bool,
}

/// Sürecin exe yolu (küçük harf); alınamazsa boş.
pub(crate) fn image_path(pid: u32) -> String {
    // SAFETY: yalnızca sorgu hakkıyla açılan tutamaç aynı fonksiyonda kapatılır; tampon yerel.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase()
    }
}

/// Pencere adayı bu aramaya uyuyor mu? PID verilmişse yalnızca o süreç; verilmemişse aynı exe.
fn wanted(s: &Search, window_pid: u32, window_exe: impl FnOnce() -> String) -> bool {
    match s.pid {
        Some(p) => window_pid == p,
        None => !s.exe.is_empty() && window_exe() == s.exe,
    }
}

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
    // SAFETY: lparam, `bring_to_front` içindeki yerel `Search`'ü gösterir ve çağrı boyunca yaşar.
    let s = unsafe { &mut *(lparam as *mut Search) };
    // SAFETY: hwnd EnumWindows'tan gelir; tamponlar yerel.
    unsafe {
        if !s.hidden && IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 || buf[..n as usize] != s.title[..] {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if wanted(s, pid, || image_path(pid)) {
            s.found = hwnd;
            if !s.close {
                return 0;
            }
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    1
}

/// Başlığı `title` olan ve (`pid` verilmişse o sürece, verilmemişse bu exe'nin bir sürecine ait)
/// üst düzey pencereyi bulur; simgedeyse eski hâline getirip öne alır. Bulunduysa `true`.
pub fn bring_to_front(title: &str, pid: Option<u32>) -> bool {
    let found = find(title, pid, false, false);
    if found.is_null() {
        return false;
    }
    // SAFETY: tutamaç az önce bulundu; pencere arada kapandıysa çağrılar etkisizdir.
    unsafe {
        // Yalnızca simgedeyse eski hâline getirilir; ekranı kaplayan pencere küçültülmez.
        if IsIconic(found) != 0 {
            ShowWindow(found, SW_RESTORE);
        }
        SetForegroundWindow(found);
    }
    true
}

/// Bu exe'nin `title` başlıklı tüm pencerelerine `WM_CLOSE` gönderir.
pub fn close_windows(title: &str) {
    find(title, None, true, true);
}

/// Bu exe'nin `title` başlıklı görünür bir penceresi varsa yanıt durumunu döndürür.
pub fn window_state(title: &str, pid: Option<u32>) -> WindowState {
    let found = find(title, pid, false, false);
    if found.is_null() {
        return WindowState::None;
    }
    // SAFETY: tutamaç az önce bulundu; arada kapandıysa IsHungAppWindow 0 döner.
    if unsafe { IsHungAppWindow(found) } != 0 {
        WindowState::Hung
    } else {
        WindowState::Visible
    }
}

fn find(title: &str, pid: Option<u32>, hidden: bool, close: bool) -> HWND {
    let exe = std::env::current_exe()
        .map(|p| path_key(&p))
        .unwrap_or_default();
    let mut s = Search {
        title: title.encode_utf16().collect(),
        pid,
        exe,
        found: std::ptr::null_mut(),
        hidden,
        close,
    };
    // SAFETY: `visit` yalnızca bu çağrı süresince, `s` yaşarken çağrılır.
    unsafe {
        EnumWindows(Some(visit), &mut s as *mut Search as LPARAM);
    }
    s.found
}

fn path_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(pid: Option<u32>, exe: &str) -> Search {
        Search {
            title: Vec::new(),
            pid,
            exe: exe.into(),
            found: std::ptr::null_mut(),
            hidden: false,
            close: false,
        }
    }

    #[test]
    fn match_by_pid_or_same_exe() {
        // PID verilmişse yalnızca o süreç; exe aranmaz.
        let s = search(Some(10), "c:\\a.exe");
        assert!(wanted(&s, 10, || panic!("exe sorulmamalı")));
        assert!(!wanted(&s, 11, || "c:\\a.exe".into()));
        // PID yoksa aynı exe; başlığı aynı olan başka bir programın penceresi (ör. Gezgin) eşleşmez.
        let s = search(None, "c:\\a.exe");
        assert!(wanted(&s, 5, || "c:\\a.exe".into()));
        assert!(!wanted(&s, 5, || "c:\\windows\\explorer.exe".into()));
        assert!(!wanted(&search(None, ""), 5, String::new));
    }
}
