//! Bildirim alanı simgesi, ipucu, balon bildirimi ve sağ tık menüsü.

use std::mem::{size_of, zeroed};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreatePopupMenu, DestroyMenu, GetCursorPos, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, MF_BYCOMMAND, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

/// Simgeden gelen fare iletileri.
pub const WM_TRAY: u32 = WM_APP + 2;
const TRAY_ID: u32 = 1;

const ID_PROFILE_BASE: u32 = 1000;
const ID_AUTOSTART: u32 = 900;
const ID_EXIT: u32 = 901;
const ID_SETTINGS: u32 = 902;

pub const TIP_CONFLICT: &str = "Orijinal AJAZZ sürücüsü açık — cihaz bırakıldı";
pub const TIP_LEFTOVER: &str = "iot_driver süreci açık kalmış — cihaz bırakıldı";
pub const TIP_DISCONNECTED: &str = "Stand bağlı değil";
pub const TIP_BROKEN: &str = "Ayar dosyası bozuk — değişiklikler kaydedilmiyor";

fn copy_wide(dst: &mut [u16], s: &str) {
    let max = dst.len() - 1;
    let mut n = 0;
    for u in s.encode_utf16().take(max) {
        dst[n] = u;
        n += 1;
    }
    dst[n] = 0;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Dizgiyi en çok `max` UTF-16 birimine kırpar (karakter ortasından bölmez).
fn truncate_utf16(s: &str, max: usize) -> String {
    let mut n = 0;
    let mut out = String::new();
    for c in s.chars() {
        n += c.len_utf16();
        if n > max {
            break;
        }
        out.push(c);
    }
    out
}

/// Tepsi ipucu metni. Windows ipucunu 127 UTF-16 birimiyle sınırlar.
pub fn tooltip(
    conflict: bool,
    leftover: bool,
    connected: bool,
    battery: Option<u8>,
    profile: &str,
    config_broken: bool,
) -> String {
    let main = if conflict && leftover {
        TIP_LEFTOVER.to_string()
    } else if conflict {
        TIP_CONFLICT.to_string()
    } else if !connected {
        TIP_DISCONNECTED.to_string()
    } else {
        let name = if profile.chars().count() > 24 {
            let mut s: String = profile.chars().take(23).collect();
            s.push('…');
            s
        } else {
            profile.to_string()
        };
        match battery {
            Some(p) => format!("ApexPanel — Pil %{p} — Profil: {name}"),
            None => format!("ApexPanel — Pil bilinmiyor — Profil: {name}"),
        }
    };
    let full = if config_broken {
        format!("{main}\n{TIP_BROKEN}")
    } else {
        main
    };
    truncate_utf16(&full, 127)
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: NOTIFYICONDATAW düz veri yapısıdır; sıfırlanmış hâli geçerlidir.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    nid
}

/// Simgeyi ekler; Explorer henüz hazır değilse false döner.
pub fn add(hwnd: HWND, icon: HICON, tip: &str) -> bool {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon;
    copy_wide(&mut nid.szTip, tip);
    // SAFETY: nid tam doldurulmuş ve yerel bir yapıdır.
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 }
}

pub fn modify(hwnd: HWND, icon: HICON, tip: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_ICON | NIF_TIP;
    nid.hIcon = icon;
    copy_wide(&mut nid.szTip, tip);
    // SAFETY: nid tam doldurulmuş ve yerel bir yapıdır.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn delete(hwnd: HWND) {
    let nid = data(hwnd);
    // SAFETY: nid yalnızca cbSize/hWnd/uID ile geçerlidir.
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Balon bildirimi (Windows bildirimi olarak görünür).
pub fn notify(hwnd: HWND, title: &str, text: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    copy_wide(&mut nid.szInfoTitle, title);
    copy_wide(&mut nid.szInfo, text);
    // SAFETY: nid tam doldurulmuş ve yerel bir yapıdır.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MenuChoice {
    Settings,
    /// Profil listesindeki sıra numarası.
    Profile(usize),
    Auto,
    Autostart,
    Exit,
}

fn auto_id(n_profiles: usize) -> u32 {
    ID_PROFILE_BASE + n_profiles as u32
}

fn decode_cmd(id: u32, n_profiles: usize) -> Option<MenuChoice> {
    match id {
        ID_SETTINGS => Some(MenuChoice::Settings),
        ID_AUTOSTART => Some(MenuChoice::Autostart),
        ID_EXIT => Some(MenuChoice::Exit),
        x if x == auto_id(n_profiles) => Some(MenuChoice::Auto),
        x if (ID_PROFILE_BASE..auto_id(n_profiles)).contains(&x) => {
            Some(MenuChoice::Profile((x - ID_PROFILE_BASE) as usize))
        }
        _ => None,
    }
}

/// Sağ tık menüsünü gösterir; seçileni döndürür (menü bloklayıcıdır, durum kilidi tutulmamalı).
pub fn show_menu(
    hwnd: HWND,
    profiles: &[String],
    pinned: Option<&str>,
    autostart: bool,
) -> Option<MenuChoice> {
    // SAFETY: menü bu işlevde yaratılıp yok edilir; metin tamponları çağrı süresince yaşar.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        AppendMenuW(
            menu,
            MF_STRING,
            ID_SETTINGS as usize,
            wide("Ayarlar…").as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        for (i, name) in profiles.iter().enumerate() {
            AppendMenuW(
                menu,
                MF_STRING,
                (ID_PROFILE_BASE + i as u32) as usize,
                wide(name).as_ptr(),
            );
        }
        let auto = auto_id(profiles.len());
        AppendMenuW(
            menu,
            MF_STRING,
            auto as usize,
            wide("Otomatik (oyuna göre)").as_ptr(),
        );
        let checked = match pinned.and_then(|p| profiles.iter().position(|n| n == p)) {
            Some(i) => ID_PROFILE_BASE + i as u32,
            None => auto,
        };
        CheckMenuRadioItem(menu, ID_PROFILE_BASE, auto, checked, MF_BYCOMMAND);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let flags = if autostart {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(
            menu,
            flags,
            ID_AUTOSTART as usize,
            wide("Windows açılışında başlat").as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, ID_EXIT as usize, wide("Çıkış").as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Menünün dışına tıklanınca kapanması için pencere öne alınmalı.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if cmd > 0 {
            decode_cmd(cmd as u32, profiles.len())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_normal_with_battery() {
        assert_eq!(
            tooltip(false, false, true, Some(86), "Varsayılan", false),
            "ApexPanel — Pil %86 — Profil: Varsayılan"
        );
    }

    #[test]
    fn tooltip_unknown_battery() {
        assert_eq!(
            tooltip(false, false, true, None, "Oyun", false),
            "ApexPanel — Pil bilinmiyor — Profil: Oyun"
        );
    }

    #[test]
    fn tooltip_conflict_wins_over_disconnected() {
        assert_eq!(
            tooltip(true, false, false, Some(50), "X", false),
            TIP_CONFLICT
        );
    }

    #[test]
    fn tooltip_conflict_names_leftover_helper() {
        assert_eq!(tooltip(true, true, false, None, "X", false), TIP_LEFTOVER);
    }

    #[test]
    fn tooltip_disconnected() {
        assert_eq!(
            tooltip(false, false, false, None, "X", false),
            TIP_DISCONNECTED
        );
    }

    #[test]
    fn tooltip_broken_config_warning_added() {
        let t = tooltip(false, false, true, Some(10), "A", true);
        assert!(t.starts_with("ApexPanel — Pil %10"));
        assert!(t.ends_with("Ayar dosyası bozuk — değişiklikler kaydedilmiyor"));
    }

    #[test]
    fn tooltip_never_exceeds_127_units() {
        let long = "ğ".repeat(200);
        let t = tooltip(false, false, true, Some(100), &long, true);
        assert!(t.encode_utf16().count() <= 127);
    }

    #[test]
    fn menu_commands_decode() {
        assert_eq!(decode_cmd(1000, 2), Some(MenuChoice::Profile(0)));
        assert_eq!(decode_cmd(1001, 2), Some(MenuChoice::Profile(1)));
        assert_eq!(decode_cmd(1002, 2), Some(MenuChoice::Auto));
        assert_eq!(decode_cmd(ID_AUTOSTART, 2), Some(MenuChoice::Autostart));
        assert_eq!(decode_cmd(ID_EXIT, 2), Some(MenuChoice::Exit));
        assert_eq!(decode_cmd(ID_SETTINGS, 2), Some(MenuChoice::Settings));
        assert_eq!(decode_cmd(1003, 2), None);
        assert_eq!(decode_cmd(1000, 0), Some(MenuChoice::Auto));
    }
}
