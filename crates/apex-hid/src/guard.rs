//! Orijinal AJAZZ sürücüsünün çalışıp çalışmadığını algılar (ToolHelp32 süreç listesi).

/// Süreç adı orijinal sürücüye ait mi? `AJAZZ Driver` ile başlar (gerçek ad
/// `AJAZZ Driver（R）.exe`, tam genişlikli parantez) ya da `iot_driver` ile başlayıp `.exe` ile biter
/// (gerçek ad `iot_driver_v193.exe`, sürüme göre sonek değişir); büyük/küçük harf önemsiz.
pub fn is_original_driver_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with("ajazz driver")
        || (lower.starts_with("iot_driver") && lower.ends_with(".exe"))
}

/// Sürücü süreçlerinden biri çalışıyor mu?
pub fn original_driver_running() -> bool {
    any_process(is_original_driver_name)
}

/// ToolHelp32 tutamacı; düşünce kapanır.
#[cfg(windows)]
struct Snapshot(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: tutamaç geçerli ve yalnızca burada bir kez kapatılıyor.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Çalışan süreçlerden (exe adı) biri `pred`i sağlıyor mu?
///
/// Güvenli taraf: süreç listesi alınamazsa (anlık görüntü ya da ilk kayıt başarısız)
/// `true` döner, yani "çalışıyor" sayılır ve aygıt açılmaz.
#[cfg(windows)]
pub fn any_process(pred: impl Fn(&str) -> bool) -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: parametresiz değerli Win32 çağrısı.
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return true;
    }
    let snap = Snapshot(handle);
    // SAFETY: PROCESSENTRY32W düz veri yapısı; sıfır geçerli bir başlangıç değeridir.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: snap geçerli tutamaç, entry dwSize ayarlı ve yazılabilir.
    if unsafe { Process32FirstW(snap.0, &mut entry) } == 0 {
        return true;
    }
    loop {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        if pred(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
            return true;
        }
        // SAFETY: yukarıdakiyle aynı.
        if unsafe { Process32NextW(snap.0, &mut entry) } == 0 {
            // Yalnızca "liste bitti" güvenli sonuçtur; başka her hata "çalışıyor" sayılır.
            // SAFETY: parametresiz Win32 çağrısı.
            return unsafe { GetLastError() } != ERROR_NO_MORE_FILES;
        }
    }
}

#[cfg(not(windows))]
pub fn any_process(_pred: impl Fn(&str) -> bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_original_driver_names() {
        assert!(is_original_driver_name("AJAZZ Driver（R）.exe"));
        assert!(is_original_driver_name("ajazz driver (R).exe"));
        assert!(is_original_driver_name("iot_driver.exe"));
        assert!(is_original_driver_name("IOT_Driver.EXE"));
        assert!(is_original_driver_name("iot_driver_v193.exe"));
        assert!(is_original_driver_name("IOT_DRIVER_V200.EXE"));
    }

    #[test]
    fn rejects_other_names() {
        assert!(!is_original_driver_name("apexprobe.exe"));
        assert!(!is_original_driver_name("explorer.exe"));
        assert!(!is_original_driver_name("my_iot_driver.exe"));
        assert!(!is_original_driver_name("iot_driver.exe.bak"));
        assert!(!is_original_driver_name(""));
    }

    #[cfg(windows)]
    #[test]
    fn any_process_finds_current_exe() {
        let exe = std::env::current_exe().unwrap();
        let me = exe.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(any_process(|n| n.to_lowercase() == me));
        // Liste gerçekten okunuyor: hiçbir şeyle eşleşmeyen süzgeç false vermeli.
        assert!(!any_process(|_| false));
    }
}
