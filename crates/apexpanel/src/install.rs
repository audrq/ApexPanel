//! Tek dosyalık kurulum ve kaldırma. Yayın dosyası `ApexPanel-Kurulum.exe` programın kendisidir:
//! bu adla (ya da `--kur` ile) çalışınca kendini `%LOCALAPPDATA%\Programs\ApexPanel` içine kurar,
//! `--kaldir` ile kaldırır. Ayar klasörüne (`%APPDATA%\ApexPanel`) kaldırırken dokunulmaz
//! (kullanıcı isterse ayarlar da silinir).

use crate::{autostart, config, winfront};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, INVALID_HANDLE_VALUE, LPARAM,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegGetValueW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
    RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_Desktop};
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

/// Sihirbaz çalışma kipi: `dry` `None` gerçek, `Some(false)` deneme-başarılı, `Some(true)` hata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetupMode {
    Install {
        dry: Option<bool>,
    },
    Uninstall {
        from_settings: bool,
        dry: Option<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InstallOptions {
    pub autostart: bool,
    pub start_menu: bool,
    pub desktop: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Existing {
    Fresh,
    Update { from: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Detected {
    pub existing: Existing,
    pub options: InstallOptions,
    pub dir: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Closing,
    Copying,
    Shortcuts,
    Registering,
}

impl Phase {
    pub fn text(self) -> &'static str {
        match self {
            Phase::Closing => "Çalışan ApexPanel kapatılıyor…",
            Phase::Copying => "Dosyalar kopyalanıyor…",
            Phase::Shortcuts => "Kısayollar oluşturuluyor…",
            Phase::Registering => "Windows Uygulamalar listesine kaydediliyor…",
        }
    }

    pub fn percent(self) -> u8 {
        match self {
            Phase::Closing => 10,
            Phase::Copying => 40,
            Phase::Shortcuts => 70,
            Phase::Registering => 90,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UninstallOptions {
    pub delete_settings: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum UPhase {
    Closing,
    Shortcuts,
    Files,
}

impl UPhase {
    pub fn text(self) -> &'static str {
        match self {
            UPhase::Closing => "Çalışan ApexPanel kapatılıyor…",
            UPhase::Shortcuts => "Kısayollar ve başlatma kaydı siliniyor…",
            UPhase::Files => "Program dosyaları kaldırılıyor…",
        }
    }

    pub fn percent(self) -> u8 {
        match self {
            UPhase::Closing => 15,
            UPhase::Shortcuts => 50,
            UPhase::Files => 85,
        }
    }
}

fn mode_from_args(args: &[String], exe_is_installer: bool) -> Option<SetupMode> {
    let has = |f: &str| args.iter().any(|a| a == f);
    let from_settings = has("--ayardan");
    if has("--kaldir") {
        return Some(SetupMode::Uninstall {
            from_settings,
            dry: None,
        });
    }
    #[cfg(debug_assertions)]
    {
        if has("--kaldir-deneme=hata") {
            return Some(SetupMode::Uninstall {
                from_settings,
                dry: Some(true),
            });
        }
        if has("--kaldir-deneme") {
            return Some(SetupMode::Uninstall {
                from_settings,
                dry: Some(false),
            });
        }
        if has("--kur-deneme=hata") {
            return Some(SetupMode::Install { dry: Some(true) });
        }
        if has("--kur-deneme") {
            return Some(SetupMode::Install { dry: Some(false) });
        }
    }
    if has("--kur") || exe_is_installer {
        return Some(SetupMode::Install { dry: None });
    }
    None
}

/// Kurulum/kaldırma kipindeyse işi yapar ve `true` döner (program sonra çıkmalı).
pub fn handle() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(mode) = mode_from_args(&args, is_installer(&exe)) else {
        return false;
    };
    let title = match mode {
        SetupMode::Install { .. } => "ApexPanel Kurulumu",
        SetupMode::Uninstall { .. } => "ApexPanel Kaldırma",
    };
    if let Err(win_err) = crate::setup::run(mode, &exe) {
        // Pencere açılamadı: gerçek kipte MessageBox akışına düşülür; deneme kipinde asla değil.
        let result = match mode {
            SetupMode::Install { dry: None } => install(&exe),
            SetupMode::Uninstall { dry: None, .. } => uninstall(),
            SetupMode::Install { dry: Some(_) } | SetupMode::Uninstall { dry: Some(_), .. } => {
                Err(win_err)
            }
        };
        if let Err(e) = result {
            message(title, &e, MB_OK | MB_ICONERROR);
        }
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

/// İlk kök `autostart` satırının değerini istenen değere çevirir; değişiklik yoksa `None`.
/// Satır yoksa ve kapatılıyorsa dosyanın başına `autostart = false` eklenir.
fn set_autostart_text(text: Option<&str>, on: bool) -> Option<String> {
    let Some(text) = text else {
        return (!on).then(|| "autostart = false\n".to_string());
    };
    let want = if on { "true" } else { "false" };
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with('[') {
            break;
        }
        if let Some(rest) = line.strip_prefix("autostart") {
            if let Some(after_eq) = rest.trim_start().strip_prefix('=') {
                let v = after_eq.trim_start();
                let current = if v.starts_with("true") {
                    "true"
                } else if v.starts_with("false") {
                    "false"
                } else {
                    ""
                };
                if !current.is_empty() {
                    if current == want {
                        return None;
                    }
                    let start = at + line.len() - v.len();
                    return Some(format!(
                        "{}{want}{}",
                        &text[..start],
                        &text[start + current.len()..]
                    ));
                }
            }
        }
        at += line.len();
    }
    if on {
        None
    } else {
        Some(format!("autostart = false\n{text}"))
    }
}

/// `config.toml` içindeki `autostart` değerini değiştirir; dosya yoksa `on = false` için oluşturur.
/// Okuma hatasında dosyaya dokunmaz; yazma geçici dosyaya yapılıp rename ile değiştirilir.
fn apply_autostart_file(path: &Path, on: bool) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Ayar dosyası okunamadı: {e}")),
    };
    let Some(new) = set_autostart_text(text.as_deref(), on) else {
        return Ok(());
    };
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("Ayar klasörü açılamadı: {e}"))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, new).map_err(|e| format!("Ayar dosyası yazılamadı: {e}"))?;
    // Windows'ta rename, var olan hedefin üstüne yazar (MOVEFILE_REPLACE_EXISTING).
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Ayar dosyası yazılamadı: {e}")
    })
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

fn desktop_shortcut_path() -> Result<PathBuf, String> {
    let mut raw: *mut u16 = null_mut();
    // SAFETY: FOLDERID_Desktop sabit bir kimliktir; başarıda `raw` CoTaskMemAlloc ile ayrılmış
    // sıfır sonlandırmalı geniş dizedir.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, 0, null_mut(), &mut raw) };
    let result = if hr >= 0 && !raw.is_null() {
        let mut len = 0usize;
        // SAFETY: `raw` geçerli ve sıfır sonlandırmalı dizedir.
        while unsafe { *raw.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` elemanlık dilim `raw` tamponunun içindedir.
        let desktop = OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) });
        Ok(PathBuf::from(desktop).join("ApexPanel.lnk"))
    } else {
        Err("Masaüstü klasörü bulunamadı".into())
    };
    if !raw.is_null() {
        // SAFETY: `raw` SHGetKnownFolderPath'in ayırdığı bloktur; her yolda bırakılır.
        unsafe { CoTaskMemFree(raw as *const c_void) };
    }
    result
}

/// Windows'un kendi araçları tam yolla çağrılır: İndirilenler'deki aynı adlı dosya çalışmasın.
fn system32(rest: &str) -> Result<PathBuf, String> {
    Ok(env_dir("SystemRoot")?.join("System32").join(rest))
}

/// `UNINSTALL_KEY` altındaki `DisplayVersion` değeri (yoksa `None`).
fn installed_version() -> Option<String> {
    let sub = wide(UNINSTALL_KEY);
    let name = wide("DisplayVersion");
    let mut buf = [0u16; 64];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: alt anahtar ve değer adı sıfır sonlandırmalı; `buf` `size` baytlık yazılabilir
    // tampondur.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let n = (size as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string())
}

/// `config.toml` içindeki kök `autostart` anahtarı (yoksa ya da dosya bozuksa `None`).
fn config_autostart() -> Option<bool> {
    let path = config::app_dir().join("config.toml");
    let text = std::fs::read_to_string(path).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    value.get("autostart")?.as_bool()
}

fn classify(display_version: Option<String>, exe_exists: bool) -> Existing {
    let from = display_version
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    if from.is_some() || exe_exists {
        Existing::Update { from }
    } else {
        Existing::Fresh
    }
}

pub(crate) fn update_text(from: Option<&str>, to: &str) -> String {
    match from {
        None => format!("Kurulu ApexPanel {to} sürümüne güncellenecek. Ayarlarınız korunur."),
        Some(v) if v == to => format!("Sürüm {to} yeniden kurulacak. Ayarlarınız korunur."),
        Some(v) => {
            let (ablative, _) = turkish_case(v);
            let (_, dative) = turkish_case(to);
            format!("Sürüm {v}'{ablative} {to}'{dative} güncellenecek. Ayarlarınız korunur.")
        }
    }
}

/// Sürümün son sayı bileşenine göre `(ayrılma, yönelme)` eklerini verir (ör. `5` → `("ten", "e")`).
fn turkish_case(version: &str) -> (&'static str, &'static str) {
    let Some(n) = version.rsplit('.').next().and_then(|s| s.parse::<u32>().ok()) else {
        return ("den", "e");
    };
    let ones = n % 10;
    let tens = (n / 10) % 10;
    let key = if ones == 0 && tens != 0 {
        tens * 10
    } else {
        ones
    };
    match key {
        0 => ("dan", "a"),
        1 => ("den", "e"),
        2 => ("den", "ye"),
        3 => ("ten", "e"),
        4 => ("ten", "e"),
        5 => ("ten", "e"),
        6 => ("dan", "ya"),
        7 => ("den", "ye"),
        8 => ("den", "e"),
        9 => ("dan", "a"),
        10 => ("dan", "a"),
        20 => ("den", "ye"),
        30 => ("dan", "a"),
        40 => ("tan", "a"),
        50 => ("den", "ye"),
        60 => ("tan", "a"),
        70 => ("ten", "e"),
        80 => ("den", "e"),
        90 => ("dan", "a"),
        _ => ("den", "e"),
    }
}

pub(crate) fn detect() -> Result<Detected, String> {
    let dir = install_dir()?;
    let target = dir.join(EXE_NAME);
    let existing = classify(installed_version(), target.exists());
    let options = match existing {
        Existing::Fresh => InstallOptions {
            autostart: true,
            start_menu: true,
            desktop: false,
        },
        Existing::Update { .. } => InstallOptions {
            autostart: config_autostart().unwrap_or_else(|| autostart::is_set(&target)),
            start_menu: shortcut_path().is_ok_and(|p| p.exists()),
            desktop: desktop_shortcut_path().is_ok_and(|p| p.exists()),
        },
    };
    Ok(Detected {
        existing,
        options,
        dir,
    })
}

fn install(source: &Path) -> Result<(), String> {
    let detected = detect()?;
    let question = format!(
        "ApexPanel kurulsun mu?\n\nKurulum klasörü: {}\nProgram Windows açılışında başlar. \
         Çalışan ApexPanel varsa kapatılır.",
        detected.dir.display()
    );
    if message(
        "ApexPanel Kurulumu",
        &question,
        MB_OKCANCEL | MB_ICONQUESTION,
    ) != IDOK
    {
        return Ok(());
    }
    let target = install_with(source, &detected.options, &|_| {})?;
    std::thread::sleep(Duration::from_millis(500));
    open_settings(&target)
}

/// Programı kurar `progress` adımlarıyla; kurulu exe yolunu döner (arka planı başlatır, `--ui` açmaz).
pub(crate) fn install_with(
    source: &Path,
    opts: &InstallOptions,
    progress: &dyn Fn(Phase),
) -> Result<PathBuf, String> {
    progress(Phase::Closing);
    close_running()?;

    progress(Phase::Copying);
    let dir = install_dir()?;
    let target = dir.join(EXE_NAME);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Kurulum klasörü açılamadı: {e}"))?;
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

    progress(Phase::Shortcuts);
    if opts.start_menu {
        create_shortcut(
            &shortcut_path()?,
            "Başlat menüsü kısayolu",
            &target,
            &dir,
        )?;
    } else if let Ok(link) = shortcut_path() {
        let _ = std::fs::remove_file(link);
    }
    if opts.desktop {
        create_shortcut(
            &desktop_shortcut_path()?,
            "Masaüstü kısayolu",
            &target,
            &dir,
        )?;
    } else if let Ok(link) = desktop_shortcut_path() {
        let _ = std::fs::remove_file(link);
    }

    progress(Phase::Registering);
    // Eski bir yolu gösteren kayıt silinir; program açılışta kurulu yolu kendisi yazar.
    let _ = autostart::set(false, &target);
    register_uninstall(&target, &dir).map_err(|e| format!("Kaldırma kaydı yazılamadı: {e}"))?;

    apply_autostart_file(&config::app_dir().join("config.toml"), opts.autostart)?;

    Command::new(&target)
        .current_dir(&dir)
        .spawn()
        .map_err(|e| format!("Program başlatılamadı: {e}"))?;
    Ok(target)
}

fn uninstall() -> Result<(), String> {
    let title = "ApexPanel Kaldırma";
    let question = "ApexPanel kaldırılsın mı?\n\nAyarlarınız ve yedekler silinmez.";
    if message(title, question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return Ok(());
    }
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let records_removed = std::cell::Cell::new(false);
    let res = uninstall_with(
        &UninstallOptions {
            delete_settings: false,
        },
        &|p| {
            if p == UPhase::Files {
                records_removed.set(true);
            }
        },
    );
    match res {
        Ok(()) => {
            message(
                title,
                "ApexPanel kaldırıldı.\n\nAyar klasörü %APPDATA%\\ApexPanel silinmedi.",
                MB_OK | MB_ICONINFORMATION,
            );
            remove_install_dir_later()
        }
        Err(e) => {
            if records_removed.get() {
                message(title, &e, MB_OK | MB_ICONERROR);
                let _ = remove_install_dir_later();
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

/// Programı kaldırır `progress` adımlarıyla; `delete_settings` ise ayar klasörünü de siler.
/// Kurulum klasörünün silinmesi süreç kapanırken `remove_install_dir_later` ile yapılır.
pub(crate) fn uninstall_with(
    opts: &UninstallOptions,
    progress: &dyn Fn(UPhase),
) -> Result<(), String> {
    let dir = install_dir()?;
    progress(UPhase::Closing);
    close_running()?;

    progress(UPhase::Shortcuts);
    autostart::set(false, &dir.join(EXE_NAME))
        .map_err(|e| format!("Açılışta başlatma kaydı silinemedi: {e}"))?;
    if let Ok(link) = shortcut_path() {
        let _ = std::fs::remove_file(link);
    }
    if let Ok(link) = desktop_shortcut_path() {
        let _ = std::fs::remove_file(link);
    }
    let key = wide(UNINSTALL_KEY);
    // SAFETY: anahtar adı sıfır sonlandırmalı; alt anahtarı yok.
    let rc = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
    if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
        return Err(format!("Kaldırma kaydı silinemedi (hata {rc})"));
    }

    progress(UPhase::Files);
    let mut settings_err = None;
    if opts.delete_settings {
        let settings_dir = config::app_dir();
        if !safe_settings_dir(&settings_dir) {
            settings_err = Some(format!(
                "Ayar klasörü silinemedi: beklenmeyen yol ({})",
                settings_dir.display()
            ));
        } else {
            match std::fs::remove_dir_all(&settings_dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => settings_err = Some(format!("Ayar klasörü silinemedi: {e}")),
            }
        }
    }
    if let Some(e) = settings_err {
        return Err(e);
    }
    Ok(())
}

/// Kurulum klasörünü süreç çıktıktan sonra silen arka plan komutunu başlatır.
/// Yalnız gerçek kaldırmada, program kayıtları silindikten sonra ve süreç kapanırken çağrılır.
pub(crate) fn remove_install_dir_later() -> Result<(), String> {
    let dir = install_dir()?;
    remove_dir_later(&dir)
}

/// Kurulu exe'yi `--ui` ile açar.
pub(crate) fn open_settings(target: &Path) -> Result<(), String> {
    let mut cmd = Command::new(target);
    cmd.arg("--ui");
    if let Some(dir) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        cmd.current_dir(dir);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Program başlatılamadı: {e}"))
}

/// Ayar klasörü mutlak yoldur ve son bileşeni `ApexPanel` olmalıdır.
fn safe_settings_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.parent().is_some()
        && dir.file_name().is_some_and(|name| name == "ApexPanel")
}

/// Silinecek yol boş, kök ya da beklenmeyen bir yolsa hiçbir şey silinmez.
fn safe_remove_path(dir: &Path, expected: &Path) -> bool {
    !dir.as_os_str().is_empty()
        && !expected.as_os_str().is_empty()
        && dir.is_absolute()
        && dir.parent().is_some()
        && dir == expected
}

/// Çalışma dizini silinecek klasörün içinde ya da kendisi mi (Windows'ta büyük/küçük harf farkı).
fn is_inside_dir(cwd: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let (cwd, dir) = (norm(cwd), norm(dir));
    !dir.is_empty() && (cwd == dir || cwd.starts_with(&format!("{dir}\\")))
}

/// Çalışan exe kendini silemez: gizli bir `cmd` klasör gidene kadar en çok ~60 sn dener.
fn remove_dir_later(dir: &Path) -> Result<(), String> {
    let expected = install_dir().unwrap_or_default();
    if !safe_remove_path(dir, &expected) {
        return Ok(());
    }
    if let Ok(cwd) = std::env::current_dir() {
        if is_inside_dir(&cwd, dir) {
            let _ = std::env::set_current_dir(std::env::temp_dir());
        }
    }
    Command::new(system32("cmd.exe")?)
        .raw_arg(
            r#"/d /c for /L %i in (1,1,60) do @if exist "%APEXPANEL_DIR%" (rmdir /s /q "%APEXPANEL_DIR%" & "%SystemRoot%\System32\ping.exe" -n 2 127.0.0.1 >nul)"#,
        )
        .env("APEXPANEL_DIR", dir)
        // Çalışma klasörü silinecek klasörün dışında olmalı.
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Kurulum klasörü silinemedi: {e}"))
}

fn create_shortcut(link: &Path, label: &str, target: &Path, dir: &Path) -> Result<(), String> {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("{label} konumu açılamadı: {e}"))?;
    }
    const SCRIPT: &str = "$ErrorActionPreference='Stop';\
        $k=(New-Object -ComObject WScript.Shell).CreateShortcut($env:APEXPANEL_LNK);\
        $k.TargetPath=$env:APEXPANEL_EXE;$k.Arguments='--ui';\
        $k.WorkingDirectory=$env:APEXPANEL_DIR;$k.Description='ApexPanel';$k.Save()";
    let status = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe")?)
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("APEXPANEL_LNK", link)
        .env("APEXPANEL_EXE", target)
        .env("APEXPANEL_DIR", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("{label} oluşturulamadı: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} oluşturulamadı"))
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
        .and_then(|()| text("Publisher", "aaudraa"))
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
    fn classify_existing_install() {
        assert_eq!(classify(None, false), Existing::Fresh);
        assert_eq!(
            classify(Some("0.2.5".into()), true),
            Existing::Update {
                from: Some("0.2.5".into())
            }
        );
        assert_eq!(classify(None, true), Existing::Update { from: None });
        assert_eq!(
            classify(Some("0.2.5".into()), false),
            Existing::Update {
                from: Some("0.2.5".into())
            }
        );
        assert_eq!(
            classify(Some("  ".into()), true),
            Existing::Update { from: None }
        );
    }

    #[test]
    fn update_text_uses_turkish_suffixes() {
        assert_eq!(
            update_text(Some("0.2.5"), "0.3.0"),
            "Sürüm 0.2.5'ten 0.3.0'a güncellenecek. Ayarlarınız korunur."
        );
        assert_eq!(
            update_text(Some("0.2.1"), "0.3.2"),
            "Sürüm 0.2.1'den 0.3.2'ye güncellenecek. Ayarlarınız korunur."
        );
        assert_eq!(
            update_text(Some("0.2.6"), "0.3.9"),
            "Sürüm 0.2.6'dan 0.3.9'a güncellenecek. Ayarlarınız korunur."
        );
        assert_eq!(
            update_text(Some("0.3.0"), "0.3.0"),
            "Sürüm 0.3.0 yeniden kurulacak. Ayarlarınız korunur."
        );
        assert_eq!(
            update_text(None, "0.3.0"),
            "Kurulu ApexPanel 0.3.0 sürümüne güncellenecek. Ayarlarınız korunur."
        );
        assert_eq!(
            update_text(Some("0.2.10"), "0.3.40"),
            "Sürüm 0.2.10'dan 0.3.40'a güncellenecek. Ayarlarınız korunur."
        );
    }

    #[test]
    fn autostart_text_variants() {
        assert_eq!(set_autostart_text(None, true), None);
        assert_eq!(
            set_autostart_text(None, false).as_deref(),
            Some("autostart = false\n")
        );
        assert_eq!(
            set_autostart_text(Some("a = 1\r\nautostart = false\r\nb = false\r\n"), true).as_deref(),
            Some("a = 1\r\nautostart = true\r\nb = false\r\n")
        );
        assert_eq!(
            set_autostart_text(Some("autostart=true"), false).as_deref(),
            Some("autostart=false")
        );
        assert_eq!(set_autostart_text(Some("autostart = true\n"), true), None);
        assert_eq!(set_autostart_text(Some("x = false\n"), true), None);
        assert_eq!(
            set_autostart_text(Some("x = 1\n[battery]\nnotify = true\n"), false).as_deref(),
            Some("autostart = false\nx = 1\n[battery]\nnotify = true\n")
        );
    }

    #[test]
    fn phase_texts_and_order() {
        let p = [
            Phase::Closing,
            Phase::Copying,
            Phase::Shortcuts,
            Phase::Registering,
        ];
        assert!(p.windows(2).all(|w| w[0].percent() < w[1].percent()));
        assert_eq!(
            Phase::Registering.text(),
            "Windows Uygulamalar listesine kaydediliyor…"
        );
        assert_eq!(UPhase::Files.text(), "Program dosyaları kaldırılıyor…");
    }

    struct TmpDir(PathBuf);
    impl TmpDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "apexpanel-install-test-{}-{}",
                tag,
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TmpDir(p)
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn apply_autostart_file_creates_only_when_disabling() {
        let t = TmpDir::new("autostart-missing");
        let path = t.0.join("config.toml");
        apply_autostart_file(&path, true).unwrap();
        assert!(!path.exists());
        apply_autostart_file(&path, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "autostart = false\n"
        );
        assert!(!t.0.join("config.toml.tmp").exists());
    }

    #[test]
    fn apply_autostart_file_keeps_non_utf8_file_untouched() {
        let t = TmpDir::new("autostart-non-utf8");
        let path = t.0.join("config.toml");
        let bytes = b"autostart = true\n\xff\xfe";
        std::fs::write(&path, bytes).unwrap();
        let err = apply_autostart_file(&path, false).unwrap_err();
        assert!(err.starts_with("Ayar dosyası okunamadı:"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!t.0.join("config.toml.tmp").exists());
    }

    #[test]
    fn apply_autostart_file_updates_existing_file() {
        let t = TmpDir::new("autostart-update");
        let path = t.0.join("config.toml");
        std::fs::write(&path, "a = 1\nautostart = false\nb = 2\n").unwrap();
        apply_autostart_file(&path, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a = 1\nautostart = true\nb = 2\n"
        );
        assert!(!t.0.join("config.toml.tmp").exists());
        // Değişiklik yoksa dosyaya yazılmaz.
        std::fs::write(&path, "a = 1\nautostart = true\nb = 2\n").unwrap();
        apply_autostart_file(&path, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a = 1\nautostart = true\nb = 2\n"
        );
    }

    #[test]
    fn settings_dir_guard_requires_absolute_apexpanel_path() {
        assert!(safe_settings_dir(Path::new(
            r"C:\Users\u\AppData\Roaming\ApexPanel"
        )));
        assert!(!safe_settings_dir(Path::new("ApexPanel")));
        assert!(!safe_settings_dir(Path::new(r"AppData\Roaming\ApexPanel")));
        assert!(!safe_settings_dir(Path::new(
            r"C:\Users\u\AppData\Roaming\Other"
        )));
        assert!(!safe_settings_dir(Path::new("")));
        assert!(!safe_settings_dir(Path::new(r"C:\")));
    }

    #[test]
    fn remove_guard_rejects_unexpected_paths() {
        let expected = Path::new(r"C:\Users\u\AppData\Local\Programs\ApexPanel");
        assert!(safe_remove_path(expected, expected));
        assert!(!safe_remove_path(Path::new(""), expected));
        assert!(!safe_remove_path(Path::new(r"C:\"), expected));
        assert!(!safe_remove_path(
            Path::new(r"C:\Users\u\AppData\Local\Programs\Other"),
            expected
        ));
        assert!(!safe_remove_path(Path::new(r"Programs\ApexPanel"), expected));
        assert!(!safe_remove_path(expected, Path::new("")));
    }

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn setup_mode_from_args() {
        assert_eq!(mode_from_args(&args(&[]), false), None);
        assert_eq!(mode_from_args(&args(&["--ui"]), false), None);
        assert_eq!(
            mode_from_args(&args(&[]), true),
            Some(SetupMode::Install { dry: None })
        );
        assert_eq!(
            mode_from_args(&args(&["--kur"]), false),
            Some(SetupMode::Install { dry: None })
        );
        assert_eq!(
            mode_from_args(&args(&["--kaldir"]), false),
            Some(SetupMode::Uninstall {
                from_settings: false,
                dry: None,
            })
        );
        assert_eq!(
            mode_from_args(&args(&["--kaldir", "--ayardan"]), true),
            Some(SetupMode::Uninstall {
                from_settings: true,
                dry: None,
            })
        );
        #[cfg(debug_assertions)]
        {
            assert_eq!(
                mode_from_args(&args(&["--kur-deneme"]), false),
                Some(SetupMode::Install { dry: Some(false) })
            );
            assert_eq!(
                mode_from_args(&args(&["--kur-deneme=hata"]), false),
                Some(SetupMode::Install { dry: Some(true) })
            );
            assert_eq!(
                mode_from_args(&args(&["--kur-deneme", "--tema=koyu"]), false),
                Some(SetupMode::Install { dry: Some(false) })
            );
            assert_eq!(
                mode_from_args(&args(&["--kaldir-deneme"]), false),
                Some(SetupMode::Uninstall {
                    from_settings: false,
                    dry: Some(false),
                })
            );
            assert_eq!(
                mode_from_args(&args(&["--kaldir-deneme=hata", "--ayardan"]), false),
                Some(SetupMode::Uninstall {
                    from_settings: true,
                    dry: Some(true),
                })
            );
        }
    }
}
