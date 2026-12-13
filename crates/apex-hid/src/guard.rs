//! Orijinal AJAZZ sürücüsünün çalışıp çalışmadığını algılar (ToolHelp32 süreç listesi).

/// Süreç adı orijinal sürücüye ait mi? `AJAZZ Driver` ile başlar (gerçek ad
/// `AJAZZ Driver（R）.exe`, tam genişlikli parantez) ya da `iot_driver.exe`; büyük/küçük harf önemsiz.
pub fn is_original_driver_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with("ajazz driver") || lower == "iot_driver.exe"
}

/// Orijinal sürücü süreçlerinden biri çalışıyor mu?
#[cfg(windows)]
pub fn original_driver_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: Win32 çağrıları; yapı sıfırlanıp dwSize ayarlanıyor, tutamaç her yolda kapatılıyor.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            // Süreçler listelenemiyorsa güvenli tarafta kal: çalışıyor say.
            return true;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if is_original_driver_name(&name) {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn original_driver_running() -> bool {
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
    }

    #[test]
    fn rejects_other_names() {
        assert!(!is_original_driver_name("apexprobe.exe"));
        assert!(!is_original_driver_name("explorer.exe"));
        assert!(!is_original_driver_name("my_iot_driver.exe"));
        assert!(!is_original_driver_name("iot_driver.exe.bak"));
        assert!(!is_original_driver_name(""));
    }
}
