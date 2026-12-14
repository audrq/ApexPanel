//! Windows açılışında başlatma (HKCU Run anahtarı).

use std::io;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "ApexPanel";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn desired(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn open(access: u32) -> io::Result<HKEY> {
    let sub = wide(SUBKEY);
    let mut key: HKEY = null_mut();
    // SAFETY: işaretçiler yerel, geçerli ve sıfır sonlandırmalı tamponlara işaret eder.
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            access,
            null_mut(),
            &mut key,
            null_mut(),
        )
    };
    check(rc)?;
    Ok(key)
}

pub fn set(enabled: bool, exe: &Path) -> io::Result<()> {
    // Kapatırken eşleşme aranmaz: eski bir exe yolunu gösteren kayıt da silinmelidir.
    if enabled && is_set(exe) {
        return Ok(());
    }
    let key = open(KEY_SET_VALUE)?;
    let name = wide(VALUE);
    let res = if enabled {
        let data = wide(&desired(exe));
        // SAFETY: key açık; data geçerli bir u16 dilimi, bayt uzunluğu doğru verilir.
        let rc = unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        };
        check(rc)
    } else {
        // SAFETY: key açık, name sıfır sonlandırmalı.
        let rc = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        if rc == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(rc)
        }
    };
    // SAFETY: key bu işlevde açıldı.
    unsafe { RegCloseKey(key) };
    res
}

/// Kayıt yoksa ya da gösterdiği dosya artık yoksa yazılması gerekir.
fn needs_write(current: Option<&str>, exists: impl Fn(&Path) -> bool) -> bool {
    match current {
        Some(v) => !exists(Path::new(v.trim_matches('"'))),
        None => true,
    }
}

/// Program açılışında kullanılır: başka bir yerden (ör. zip klasöründen) çalıştırılan kopya,
/// çalışır durumdaki bir Run kaydını kendi yoluna çevirmez.
pub fn sync(enabled: bool, exe: &Path) -> io::Result<()> {
    if enabled && !needs_write(current().as_deref(), |p| p.exists()) {
        return Ok(());
    }
    set(enabled, exe)
}

pub fn is_set(exe: &Path) -> bool {
    current().is_some_and(|v| v == desired(exe))
}

fn current() -> Option<String> {
    let Ok(key) = open(KEY_QUERY_VALUE) else {
        return None;
    };
    let name = wide(VALUE);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buf, size baytlık geçerli yazılabilir tampondur.
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        )
    };
    // SAFETY: key bu işlevde açıldı.
    unsafe { RegCloseKey(key) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let n = (size as usize / 2).min(buf.len());
    let got = String::from_utf16_lossy(&buf[..n]);
    Some(got.trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_keeps_a_working_entry() {
        let v = Some("\"C:\\a\\apexpanel.exe\"");
        assert!(needs_write(None, |_| true));
        assert!(!needs_write(v, |p| p == Path::new(r"C:\a\apexpanel.exe")));
        assert!(needs_write(v, |_| false));
    }

    /// Gerçek HKCU'ya yazar; yalnızca elle çalıştırılır.
    #[test]
    #[ignore]
    fn real_registry_roundtrip() {
        let exe = Path::new(r"C:\ApexPanel-test\apexpanel.exe");
        set(true, exe).unwrap();
        assert!(is_set(exe));
        set(false, exe).unwrap();
        assert!(!is_set(exe));
        // Eski yola ait kayıt da kapatınca silinir.
        set(true, Path::new(r"C:\ApexPanel-eski\apexpanel.exe")).unwrap();
        set(false, exe).unwrap();
        assert!(!is_set(Path::new(r"C:\ApexPanel-eski\apexpanel.exe")));
    }
}
