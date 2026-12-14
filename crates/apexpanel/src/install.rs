//! Tek dosyalık kurulum ve kaldırma. Yayın dosyası `ApexPanel-Kurulum.exe` programın kendisidir:
//! bu adla (ya da `--kur` ile) çalışınca kendini `%LOCALAPPDATA%\Programs\ApexPanel` içine kurar,
//! `--kaldir` ile kaldırır. Ayar klasörüne (`%APPDATA%\ApexPanel`) kaldırırken dokunulmaz.

use crate::{autostart, config, winfront};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, INVALID_HANDLE_VALUE, LPARAM,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, MessageBoxW,
    PostMessageW, IDOK, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_OKCANCEL,
    MB_SETFOREGROUND, WM_CLOSE,
};

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ApexPanel";
const EXE_NAME: &str = "apexpanel.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CLOSE_WAIT: Duration = Duration::from_secs(10);
const TERMINATE_WAIT_MS: u32 = 5_000;

/// Kurulum/kaldırma kipindeyse işi yapar ve `true` döner (program sonra çıkmalı).
pub fn handle() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let exe = std::env::current_exe().unwrap_or_default();
    let (title, result) = if has("--kaldir") {
        ("ApexPanel Kaldırma", uninstall())
    } else if has("--kur") || is_installer(&exe) {
        ("ApexPanel Kurulumu", install(&exe))
    } else {
        return false;
    };
    if let Err(e) = result {
        message(title, &e, MB_OK | MB_ICONERROR);
    }
    true
}

/// İndirilen kurulum dosyası mı (tarayıcı adın sonuna " (1)" ekleyebilir).
fn is_installer(exe: &Path) -> bool {
    exe.file_stem().is_some_and(|s| {
        s.to_string_lossy()
            .to_lowercase()
            .starts_with("apexpanel-kurulum")
    })
}

fn uninstall_command(exe: &Path) -> String {
    format!("\"{}\" --kaldir", exe.display())
}

/// İlk `autostart = false` satırını `true` yapar; değişiklik yoksa `None`.
fn enable_autostart(text: &str) -> Option<String> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let value = line
            .strip_prefix("autostart")
            .and_then(|r| r.trim_start().strip_prefix('='))
            .map(str::trim_start);
        if let Some(v) = value.filter(|v| v.starts_with("false")) {
            let start = at + line.len() - v.len();
            return Some(format!("{}true{}", &text[..start], &text[start + 5..]));
        }
        at += line.len();
    }
    None
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message(title: &str, text: &str, style: u32) -> i32 {
    let (title, text) = (wide(title), wide(text));
    // SAFETY: iki dize de sıfır sonlandırmalı ve çağrı boyunca yaşar; sahip pencere yok.
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            style | MB_SETFOREGROUND,
        )
    }
}

fn env_dir(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("{name} ortam değişkeni boş"))
}

fn install_dir() -> Result<PathBuf, String> {
    Ok(env_dir("LOCALAPPDATA")?.join(r"Programs\ApexPanel"))
}

fn shortcut_path() -> Result<PathBuf, String> {
    Ok(env_dir("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\ApexPanel.lnk"))
}

/// Windows'un kendi araçları tam yolla çağrılır: İndirilenler'deki aynı adlı dosya çalışmasın.
fn system32(rest: &str) -> Result<PathBuf, String> {
    Ok(env_dir("SystemRoot")?.join("System32").join(rest))
}

fn install(source: &Path) -> Result<(), String> {
    let dir = install_dir()?;
    let target = dir.join(EXE_NAME);
    let question = format!(
        "ApexPanel kurulsun mu?\n\nKurulum klasörü: {}\nProgram Windows açılışında başlar. \
         Çalışan ApexPanel varsa kapatılır.",
        dir.display()
    );
    if message(
        "ApexPanel Kurulumu",
        &question,
        MB_OKCANCEL | MB_ICONQUESTION,
    ) != IDOK
    {
        return Ok(());
    }
    close_running()?;

    std::fs::create_dir_all(&dir).map_err(|e| format!("Kurulum klasörü açılamadı: {e}"))?;
    let first = !target.exists();
    let same = matches!(
        (source.canonicalize(), target.canonicalize()),
        (Ok(a), Ok(b)) if a == b
    );
    if !same {
        std::fs::copy(source, &target).map_err(|e| format!("Program kopyalanamadı: {e}"))?;
    }
    // İnternetten gelen dosya işareti kurulu kopyada kalmasın (SmartScreen).
    let _ = std::fs::remove_file(format!("{}:Zone.Identifier", target.display()));
    // Eski zip kurulumunun betikleri artık geçersiz.
    for old in ["kaldir.ps1", "kaldir.cmd"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    // Yalnızca ilk kurulumda: güncellemede kullanıcının seçimi korunur.
    if first {
        let path = config::app_dir().join("config.toml");
        if let Some(new) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| enable_autostart(&t))
        {
            std::fs::write(&path, new).map_err(|e| format!("Ayar dosyası yazılamadı: {e}"))?;
        }
    }
    create_shortcut(&target, &dir)?;
    // Eski bir yolu gösteren kayıt silinir; program açılışta kurulu yolu kendisi yazar.
    let _ = autostart::set(false, &target);
    register_uninstall(&target, &dir).map_err(|e| format!("Kaldırma kaydı yazılamadı: {e}"))?;

    let start = |args: &[&str]| {
        Command::new(&target)
            .args(args)
            .current_dir(&dir)
            .spawn()
            .map_err(|e| format!("Program başlatılamadı: {e}"))
    };
    start(&[])?;
    std::thread::sleep(Duration::from_millis(500));
    start(&["--ui"])?;
    Ok(())
}

fn uninstall() -> Result<(), String> {
    let title = "ApexPanel Kaldırma";
    let question = "ApexPanel kaldırılsın mı?\n\nAyarlarınız ve yedekler silinmez.";
    if message(title, question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return Ok(());
    }
    let dir = install_dir()?;
    close_running()?;
    autostart::set(false, &dir.join(EXE_NAME))
        .map_err(|e| format!("Açılışta başlatma kaydı silinemedi: {e}"))?;
    let _ = std::fs::remove_file(shortcut_path()?);
    let key = wide(UNINSTALL_KEY);
    // SAFETY: anahtar adı sıfır sonlandırmalı; alt anahtarı yok.
    let rc = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
    if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
        return Err(format!("Kaldırma kaydı silinemedi (hata {rc})"));
    }
    message(
        title,
        "ApexPanel kaldırıldı.\n\nAyar klasörü %APPDATA%\\ApexPanel silinmedi.",
        MB_OK | MB_ICONINFORMATION,
    );
    remove_dir_later(&dir)
}

/// Çalışan exe kendini silemez: gizli bir `cmd` birkaç saniye bekleyip klasörü kaldırır.
fn remove_dir_later(dir: &Path) -> Result<(), String> {
    Command::new(system32("cmd.exe")?)
        .raw_arg(
            r#"/d /c ""%SystemRoot%\System32\ping.exe" -n 4 127.0.0.1 >nul & rmdir /s /q "%APEXPANEL_DIR%"""#,
        )
        .env("APEXPANEL_DIR", dir)
        // Çalışma klasörü silinecek klasörün dışında olmalı.
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Kurulum klasörü silinemedi: {e}"))
}

fn create_shortcut(target: &Path, dir: &Path) -> Result<(), String> {
    let link = shortcut_path()?;
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Kısayol klasörü açılamadı: {e}"))?;
    }
    const SCRIPT: &str = "$ErrorActionPreference='Stop';\
        $k=(New-Object -ComObject WScript.Shell).CreateShortcut($env:APEXPANEL_LNK);\
        $k.TargetPath=$env:APEXPANEL_EXE;$k.Arguments='--ui';\
        $k.WorkingDirectory=$env:APEXPANEL_DIR;$k.Description='ApexPanel';$k.Save()";
    let status = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe")?)
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("APEXPANEL_LNK", &link)
        .env("APEXPANEL_EXE", target)
        .env("APEXPANEL_DIR", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Başlat menüsü kısayolu oluşturulamadı: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Başlat menüsü kısayolu oluşturulamadı".into())
    }
}

fn register_uninstall(exe: &Path, dir: &Path) -> std::io::Result<()> {
    let sub = wide(UNINSTALL_KEY);
    let mut key: HKEY = null_mut();
    // SAFETY: işaretçiler yerel, geçerli ve sıfır sonlandırmalı tamponlara işaret eder.
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null_mut(),
            &mut key,
            null_mut(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(rc as i32));
    }
    let set = |name: &str, kind: REG_VALUE_TYPE, data: &[u8]| {
        let name = wide(name);
        // SAFETY: key açık; name sıfır sonlandırmalı, data verilen uzunlukta geçerli.
        let rc = unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                kind,
                data.as_ptr(),
                data.len() as u32,
            )
        };
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(rc as i32))
        }
    };
    let text = |name: &str, value: &str| {
        let bytes: Vec<u8> = wide(value).into_iter().flat_map(u16::to_le_bytes).collect();
        set(name, REG_SZ, &bytes)
    };
    let number = |name: &str, value: u32| set(name, REG_DWORD, &value.to_le_bytes());
    let size_kb = std::fs::metadata(exe).map_or(0, |m| (m.len() / 1024) as u32);
    let exe_text = exe.display().to_string();
    let result = text("DisplayName", "ApexPanel")
        .and_then(|()| text("DisplayVersion", env!("CARGO_PKG_VERSION")))
        .and_then(|()| text("DisplayIcon", &exe_text))
        .and_then(|()| text("Publisher", "audrq"))
        .and_then(|()| text("InstallLocation", &dir.display().to_string()))
        .and_then(|()| text("UninstallString", &uninstall_command(exe)))
        .and_then(|()| number("NoModify", 1))
        .and_then(|()| number("NoRepair", 1))
        .and_then(|()| number("EstimatedSize", size_kb));
    // SAFETY: key bu işlevde açıldı.
    unsafe { RegCloseKey(key) };
    result
}

/// Arka planın gizli penceresine ve ayar pencerelerine `WM_CLOSE`.
unsafe extern "system" fn close_window(hwnd: HWND, _: LPARAM) -> i32 {
    let mut buf = [0u16; 64];
    // SAFETY: hwnd EnumWindows'tan gelir; tamponlar yerel ve uzunlukları doğru verilir.
    unsafe {
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let mut close = String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "ApexPanelHub";
        if !close {
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "ApexPanel" {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                close = winfront::image_path(pid).ends_with(&format!("\\{EXE_NAME}"));
            }
        }
        if close {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    1
}

/// Kendisi dışındaki `apexpanel.exe` süreçleri.
fn other_processes() -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: anlık görüntü tutamacı bu işlevde kapatılır; `entry` boyutu doldurulmuş düz veridir.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case(EXE_NAME) && entry.th32ProcessID != std::process::id() {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}

/// Önce düzgün kapatma (arka plan cihaza yazıyorsa bitirir); 10 sn sonra hâlâ açıksa zorla.
fn close_running() -> Result<(), String> {
    if other_processes().is_empty() {
        return Ok(());
    }
    // SAFETY: geri çağırım yalnızca bu çağrı süresince çalışır; parametre kullanılmaz.
    unsafe { EnumWindows(Some(close_window), 0) };
    let start = Instant::now();
    while !other_processes().is_empty() && start.elapsed() < CLOSE_WAIT {
        std::thread::sleep(Duration::from_millis(200));
    }
    for pid in other_processes() {
        // SAFETY: yalnızca sonlandırma ve bekleme hakkıyla açılan tutamaç hemen kapatılır.
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 0);
                WaitForSingleObject(h, TERMINATE_WAIT_MS);
                CloseHandle(h);
            }
        }
    }
    // Açılamayan ya da sonlanmayan süreç varsa hiçbir dosyaya ve kayda dokunulmaz.
    if other_processes().is_empty() {
        Ok(())
    } else {
        Err(
            "Çalışan ApexPanel kapatılamadı; hiçbir şey değiştirilmedi. Görev Yöneticisi'nden \
             apexpanel.exe sürecini sonlandırıp yeniden deneyin."
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_is_recognized_by_name() {
        for yes in [
            r"C:\x\ApexPanel-Kurulum.exe",
            r"C:\x\apexpanel-kurulum (1).EXE",
        ] {
            assert!(is_installer(Path::new(yes)), "{yes}");
        }
        for no in [r"C:\x\apexpanel.exe", r"C:\ApexPanel-Kurulum\apexpanel.exe"] {
            assert!(!is_installer(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn uninstall_command_quotes_the_path() {
        assert_eq!(
            uninstall_command(Path::new(r"C:\a b\apexpanel.exe")),
            r#""C:\a b\apexpanel.exe" --kaldir"#
        );
    }

    #[test]
    fn autostart_is_enabled_only_where_disabled() {
        assert_eq!(
            enable_autostart("a = 1\r\nautostart = false\r\nb = false\r\n").as_deref(),
            Some("a = 1\r\nautostart = true\r\nb = false\r\n")
        );
        assert_eq!(
            enable_autostart("autostart=false").as_deref(),
            Some("autostart=true")
        );
        assert_eq!(enable_autostart("autostart = true\n"), None);
        assert_eq!(enable_autostart("x = false\n"), None);
    }
}
