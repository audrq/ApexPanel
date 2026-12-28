//! Win32 "Aç" iletişim kutusuyla dosya seçimi (exe, resim, GIF).

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

/// Modal dosya iletişim kutusu açık mı (kapanış bekçisi bu sırada süreci öldürmez).
static MODAL_OPEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn modal_open() -> bool {
    MODAL_OPEN.load(Ordering::SeqCst)
}

struct ModalGuard;

impl ModalGuard {
    fn enter() -> Self {
        MODAL_OPEN.store(true, Ordering::SeqCst);
        ModalGuard
    }
}

impl Drop for ModalGuard {
    fn drop(&mut self) {
        MODAL_OPEN.store(false, Ordering::SeqCst);
    }
}

/// Etkin pencere (arayüz iş parçacığının penceresi); `pick_exe`ya sahip olarak verilir.
pub fn active_window() -> Option<HWND> {
    // SAFETY: parametresiz sorgu; dönen tutamaç yalnızca hemen kullanılır.
    let h = unsafe { GetActiveWindow() };
    (!h.is_null()).then_some(h)
}

/// Kullanıcıya bir `.exe` seçtirir; tam yolu döndürür, vazgeçilirse `None`. Çağıran iş
/// parçacığını iletişim kutusu kapanana dek bloklar (modal).
pub fn pick_exe(owner: Option<HWND>) -> Option<String> {
    let filter = crate::i18n::pick(
        "Programs (*.exe)\0*.exe\0\0",
        "应用程序 (*.exe)\0*.exe\0\0",
        "Programlar (*.exe)\0*.exe\0\0",
    );
    let title = crate::i18n::pick("Select program\0", "选择程序\0", "Program seç\0");
    pick(owner, filter, title)
}

pub fn pick_media(owner: Option<HWND>) -> Option<String> {
    let filter = crate::i18n::pick(
        "Images and GIFs (*.png;*.jpg;*.jpeg;*.gif)\0*.png;*.jpg;*.jpeg;*.gif\0\0",
        "图片与 GIF (*.png;*.jpg;*.jpeg;*.gif)\0*.png;*.jpg;*.jpeg;*.gif\0\0",
        "Resim ve GIF (*.png;*.jpg;*.jpeg;*.gif)\0*.png;*.jpg;*.jpeg;*.gif\0\0",
    );
    let title = crate::i18n::pick(
        "Select image or GIF\0",
        "选择图片或 GIF\0",
        "Resim ya da GIF seç\0",
    );
    pick(owner, filter, title)
}

/// `filter` ve `title` sıfır sonlandırmalı (filtre çift sıfırlı) olmalı.
fn pick(owner: Option<HWND>, filter: &str, title: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().collect();
    let _modal = ModalGuard::enter();
    // SAFETY: OPENFILENAMEW tümüyle sıfırlanıp ardından gerekli alanlar dolduruluyor; işaret
    // edilen tamponlar (buf, filter, title) çağrı boyunca yaşıyor.
    let ok = unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner.unwrap_or(null_mut());
        ofn.lpstrFilter = filter.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrInitialDir = null();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        GetOpenFileNameW(&mut ofn)
    };
    if ok == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn modal_guard_tracks_open_state() {
        assert!(!super::modal_open());
        {
            let _guard = super::ModalGuard::enter();
            assert!(super::modal_open());
        }
        assert!(!super::modal_open());
    }
}
