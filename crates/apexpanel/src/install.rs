//! Tek dosyalık kurulum ve kaldırma. Yayın dosyası `ApexPanel-Kurulum.exe` programın kendisidir:
//! bu adla (ya da `--kur` ile) çalışınca kendini `%LOCALAPPDATA%\Programs\ApexPanel` içine kurar,
//! `--kaldir` ile kaldırır. Ayar klasörüne (`%APPDATA%\ApexPanel`) kaldırırken dokunulmaz
//! (kullanıcı isterse ayarlar da silinir).

use crate::{autostart, config, wide, winfront};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND,
    INVALID_HANDLE_VALUE, LPARAM,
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
    CreateMutexW, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_Desktop};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, MessageBoxW,
    PostMessageW, IDOK, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_OKCANCEL,
    MB_SETFOREGROUND, WM_CLOSE,
};

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ApexPanel";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const EXE_NAME: &str = "apexpanel.exe";
const SETUP_MUTEX: &str = "Local\\ApexPanel-Kurulum";
const SETUP_TITLE_INSTALL: &str = "ApexPanel Kurulumu";
const SETUP_TITLE_UNINSTALL: &str = "ApexPanel Kaldırma";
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
        use crate::i18n::pick;
        match self {
            Phase::Closing => pick(
                "Closing running ApexPanel…",
                "正在关闭运行中的 ApexPanel…",
                "Çalışan ApexPanel kapatılıyor…",
            ),
            Phase::Copying => pick("Copying files…", "正在复制程序文件…", "Dosyalar kopyalanıyor…"),
            Phase::Shortcuts => pick(
                "Creating shortcuts…",
                "正在创建快捷方式…",
                "Kısayollar oluşturuluyor…",
            ),
            Phase::Registering => pick(
                "Registering in Windows Apps…",
                "正在注册到 Windows 应用列表…",
                "Windows Uygulamalar listesine kaydediliyor…",
            ),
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
        use crate::i18n::pick;
        match self {
            UPhase::Closing => pick(
                "Closing running ApexPanel…",
                "正在关闭运行中的 ApexPanel…",
                "Çalışan ApexPanel kapatılıyor…",
            ),
            UPhase::Shortcuts => pick(
                "Removing shortcuts and startup entry…",
                "正在移除快捷方式与开机启动项…",
                "Kısayollar ve başlatma kaydı siliniyor…",
            ),
            UPhase::Files => pick(
                "Removing program files…",
                "正在移除程序文件…",
                "Program dosyaları kaldırılıyor…",
            ),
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

/// Gerçek sihirbaz kipi tek örnek kilidini kullanır; deneme kipleri gerçek kipi engellemez.
fn setup_mutex_needed(mode: SetupMode) -> bool {
    matches!(
        mode,
        SetupMode::Install { dry: None } | SetupMode::Uninstall { dry: None, .. }
    )
}

/// Açık olan kurulum/kaldırma penceresini öne getirir; bulunamazsa kısa bilgi gösterilir.
fn bring_setup_to_front() -> bool {
    [
        SETUP_TITLE_INSTALL,
        SETUP_TITLE_UNINSTALL,
        "ApexPanel Setup",
        "ApexPanel Uninstall",
        "ApexPanel 安装",
        "ApexPanel 卸载",
    ]
    .iter()
    .any(|title| winfront::bring_to_front(title, None))
}

/// Kurulum/kaldırma kipindeyse işi yapar ve `true` döner (program sonra çıkmalı).
pub fn handle() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(mode) = mode_from_args(&args, is_installer(&exe)) else {
        return false;
    };
    let (cfg, _) = config::Config::load(&config::app_dir().join("config.toml"));
    crate::i18n::set_global_locale(cfg.language.resolve());
    // Deneme kipleri kilidi atlar; ikinci gerçek örnek açık pencereyi öne getirir ya da bilgi verir.
    let setup_mutex = if setup_mutex_needed(mode) {
        let name = wide(SETUP_MUTEX);
        // SAFETY: ad sıfır sonlandırmalı ve çağrı boyunca yaşar; tutamaç iş bitene dek açık kalır.
        let handle = unsafe { CreateMutexW(null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            None
        } else if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: tutamaç bu işlevde açıldı ve başka yerde kullanılmıyor.
            unsafe { CloseHandle(handle) };
            if !bring_setup_to_front() {
                message(
                    "ApexPanel",
                    crate::i18n::pick(
                        "ApexPanel setup or uninstall window is already open.",
                        "ApexPanel 安装或卸载窗口已在打开状态。",
                        "ApexPanel kurulum ya da kaldırma penceresi zaten açık.",
                    ),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            return true;
        } else {
            Some(handle)
        }
    } else {
        None
    };
    let title = match mode {
        SetupMode::Install { .. } => {
            crate::i18n::pick("ApexPanel Setup", "ApexPanel 安装", SETUP_TITLE_INSTALL)
        }
        SetupMode::Uninstall { .. } => {
            crate::i18n::pick("ApexPanel Uninstall", "ApexPanel 卸载", SETUP_TITLE_UNINSTALL)
        }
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
    if let Some(handle) = setup_mutex {
        // SAFETY: tutamaç bu işlevde açıldı ve başka yerde kullanılmıyor.
        unsafe { CloseHandle(handle) };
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutostartLine {
    NotKey,
    KeyNonBool,
    Bool { start: usize, value: bool },
}

#[derive(Debug, Clone, Copy)]
enum MultiBlock {
    Basic,
    Literal,
}

#[derive(Debug, Default)]
struct LexState {
    depth: i32,
    block: Option<MultiBlock>,
}

fn trim_ws(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

/// Satırın başındaki (ilk satırdaysa) BOM'u ve boşlukları atlar; (ofset, kalan) döner.
fn line_prefix(line: &str, first: bool) -> (usize, &str) {
    let mut start = 0;
    if first {
        if let Some(rest) = line.strip_prefix('\u{FEFF}') {
            start = line.len() - rest.len();
        }
    }
    let rest = &line[start..];
    let trimmed = trim_ws(rest);
    (start + rest.len() - trimmed.len(), trimmed)
}

/// Kök `autostart` anahtarının ardından gelen dilim; `autostartx` ya da `autostart.x` eşleşmez.
fn autostart_key_rest(s: &str) -> Option<&str> {
    let rest = s
        .strip_prefix("autostart")
        .or_else(|| s.strip_prefix("\"autostart\""))
        .or_else(|| s.strip_prefix("'autostart'"))?;
    rest.chars()
        .next()
        .is_some_and(|c| c == '=' || c == ' ' || c == '\t')
        .then_some(rest)
}

fn bool_token_end(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '#'))
}

fn scan_autostart_line(line: &str, first: bool) -> AutostartLine {
    let (base, s) = line_prefix(line, first);
    if s.is_empty()
        || s.starts_with('[')
        || s.starts_with('#')
        || s.starts_with('\r')
        || s.starts_with('\n')
    {
        return AutostartLine::NotKey;
    }
    let Some(rest) = autostart_key_rest(s) else {
        return AutostartLine::NotKey;
    };
    let rest_offset = base + (s.len() - rest.len());
    let after_key_ws = trim_ws(rest);
    let ws_len = rest.len() - after_key_ws.len();
    let Some(value_area) = after_key_ws.strip_prefix('=') else {
        return AutostartLine::KeyNonBool;
    };
    let value = trim_ws(value_area);
    let value_start = rest_offset + ws_len + 1 + (value_area.len() - value.len());
    let parsed = if let Some(after) = value.strip_prefix("true") {
        bool_token_end(after).then_some(true)
    } else if let Some(after) = value.strip_prefix("false") {
        bool_token_end(after).then_some(false)
    } else {
        None
    };
    match parsed {
        Some(value) => AutostartLine::Bool {
            start: value_start,
            value,
        },
        None => AutostartLine::KeyNonBool,
    }
}

/// Satırın çok satırlı dizge/dizi durumunu günceller; kök anahtar ararken bu satırları atlatır.
fn scan_lex(line: &str, state: &mut LexState) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(block) = state.block {
            if matches!(block, MultiBlock::Basic) && bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            let close: &[u8] = match block {
                MultiBlock::Basic => b"\"\"\"",
                MultiBlock::Literal => b"'''",
            };
            if bytes[i..].starts_with(close) {
                state.block = None;
                i += close.len();
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'#' => break,
            b'"' => {
                if bytes[i..].starts_with(b"\"\"\"") {
                    state.block = Some(MultiBlock::Basic);
                    i += 3;
                } else {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            i = (i + 2).min(bytes.len());
                        } else if bytes[i] == b'"' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
            b'\'' => {
                if bytes[i..].starts_with(b"'''") {
                    state.block = Some(MultiBlock::Literal);
                    i += 3;
                } else {
                    i += 1;
                    while i < bytes.len() && bytes[i] != b'\'' {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                }
            }
            b'[' | b'{' => {
                state.depth += 1;
                i += 1;
            }
            b']' | b'}' => {
                state.depth = (state.depth - 1).max(0);
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// İlk kök `autostart` satırının değerini istenen değere çevirir; değişiklik yoksa `None`.
/// Satır yoksa ve kapatılıyorsa dosyanın başına (BOM'dan sonra) `autostart = false` eklenir.
fn set_autostart_text(text: Option<&str>, on: bool) -> Option<String> {
    let Some(text) = text else {
        return (!on).then(|| "autostart = false\n".to_string());
    };
    let want = if on { "true" } else { "false" };
    let mut at = 0usize;
    let mut key_seen = false;
    let mut lex = LexState::default();
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let at_root = lex.depth == 0 && lex.block.is_none();
        if at_root {
            let (_, trimmed) = line_prefix(line, index == 0);
            // Tablo başladıktan sonraki anahtarlar kök değildir.
            if trimmed.starts_with('[') {
                break;
            }
            match scan_autostart_line(line, index == 0) {
                AutostartLine::Bool { start, value } => {
                    if value == on {
                        return None;
                    }
                    let token_len = if value { 4 } else { 5 };
                    let start = at + start;
                    return Some(format!(
                        "{}{want}{}",
                        &text[..start],
                        &text[start + token_len..]
                    ));
                }
                AutostartLine::KeyNonBool => key_seen = true,
                AutostartLine::NotKey => {}
            }
        }
        scan_lex(line, &mut lex);
        at += line.len();
    }
    if key_seen || on {
        return None;
    }
    // Çözümlenemeyen biçimde (ör. noktalı anahtar) kökte zaten `autostart` varsa ikinci eklenmez.
    let root_has = toml::from_str::<toml::Value>(text)
        .ok()
        .is_some_and(|value| value.get("autostart").is_some());
    if root_has {
        return None;
    }
    let bom = if text.starts_with('\u{FEFF}') {
        "\u{FEFF}"
    } else {
        ""
    };
    Some(format!(
        "{bom}autostart = false\n{}",
        &text[bom.len()..]
    ))
}

/// `config.toml` içindeki `autostart` değerini değiştirir; dosya yoksa `on = false` için oluşturur.
/// Kaynak ya da sonuç geçerli TOML değilse dosyaya dokunmaz; yazma geçici dosyaya yapılıp rename ile değiştirilir.
fn apply_autostart_file(path: &Path, on: bool) -> Result<(), String> {
    use crate::i18n::{locale, Locale};
    let text = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(match locale() {
                Locale::En => format!("Could not read settings file: {e}"),
                Locale::ZhCn => format!("无法读取配置文件：{e}"),
                Locale::Tr => format!("Ayar dosyası okunamadı: {e}"),
            })
        }
    };
    let corrupted_err = |e: toml::de::Error| match locale() {
        Locale::En => format!("Settings file is corrupted: {e}"),
        Locale::ZhCn => format!("配置文件已损坏：{e}"),
        Locale::Tr => format!("Ayar dosyası bozuk: {e}"),
    };
    if let Some(existing) = text.as_deref() {
        if let Err(e) = toml::from_str::<toml::Value>(existing) {
            return Err(corrupted_err(e));
        }
    }
    let Some(new) = set_autostart_text(text.as_deref(), on) else {
        return Ok(());
    };
    if let Err(e) = toml::from_str::<toml::Value>(&new) {
        return Err(corrupted_err(e));
    }
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| match locale() {
            Locale::En => format!("Could not create settings folder: {e}"),
            Locale::ZhCn => format!("无法创建配置目录：{e}"),
            Locale::Tr => format!("Ayar klasörü açılamadı: {e}"),
        })?;
    }
    let write_err = |e: std::io::Error| match locale() {
        Locale::En => format!("Could not write settings file: {e}"),
        Locale::ZhCn => format!("无法写入配置文件：{e}"),
        Locale::Tr => format!("Ayar dosyası yazılamadı: {e}"),
    };
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, new).map_err(write_err)?;
    // Windows'ta rename, var olan hedefin üstüne yazar (MOVEFILE_REPLACE_EXISTING).
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        write_err(e)
    })
}

fn message(title: &str, text: &str, style: u32) -> i32 {
    let (title, text) = (crate::wide(title), crate::wide(text));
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
        .ok_or_else(|| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Environment variable {name} is empty"),
            crate::i18n::Locale::ZhCn => format!("环境变量 {name} 为空"),
            crate::i18n::Locale::Tr => format!("{name} ortam değişkeni boş"),
        })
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
        Err(crate::i18n::pick(
            "Desktop folder could not be found",
            "未找到桌面文件夹",
            "Masaüstü klasörü bulunamadı",
        )
        .into())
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

/// Gerçek Run kaydı kurulu hedefi gösteriyor mu? Kayıt okunamıyorsa `None`.
fn run_autostart(target: &Path) -> Option<bool> {
    let sub = wide(RUN_KEY);
    let name = wide("ApexPanel");
    let mut buf = [0u16; 1024];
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
    if rc == ERROR_FILE_NOT_FOUND {
        return Some(false);
    }
    if rc != ERROR_SUCCESS {
        return None;
    }
    Some(autostart::is_set_or_legacy(target))
}

/// Seçenek için açılışta başlatma değeri: ilk kurulumda korunmuş config, güncellemede Run kaydı
/// (okunamazsa config) esas alınır.
fn autostart_choice(existing: &Existing, run: Option<bool>, config: Option<bool>) -> bool {
    match existing {
        Existing::Fresh => config.unwrap_or(true),
        Existing::Update { .. } => run.or(config).unwrap_or(true),
    }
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
    crate::i18n::installer_update_text(from, to)
}

pub(crate) fn detect() -> Result<Detected, String> {
    let dir = install_dir()?;
    let target = dir.join(EXE_NAME);
    let existing = classify(installed_version(), target.exists());
    let run = match &existing {
        Existing::Update { .. } => run_autostart(&target),
        Existing::Fresh => None,
    };
    let autostart = autostart_choice(&existing, run, config_autostart());
    let options = match existing {
        Existing::Fresh => InstallOptions {
            autostart,
            start_menu: true,
            desktop: false,
        },
        Existing::Update { .. } => InstallOptions {
            autostart,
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
    let (title, question) = match crate::i18n::locale() {
        crate::i18n::Locale::En => (
            "ApexPanel Setup",
            format!(
                "Install ApexPanel?\n\nInstall folder: {}\nStarts automatically with Windows. Running ApexPanel instances will be closed.",
                detected.dir.display()
            ),
        ),
        crate::i18n::Locale::ZhCn => (
            "ApexPanel 安装",
            format!(
                "确定安装 ApexPanel？\n\n安装目录：{}\n将随 Windows 开机启动，正在运行的 ApexPanel 将先关闭。",
                detected.dir.display()
            ),
        ),
        crate::i18n::Locale::Tr => (
            "ApexPanel Kurulumu",
            format!(
                "ApexPanel kurulsun mu?\n\nKurulum klasörü: {}\nProgram Windows açılışında başlar. Çalışan ApexPanel varsa kapatılır.",
                detected.dir.display()
            ),
        ),
    };
    if message(title, &question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return Ok(());
    }
    let target = install_with(source, &detected.options, &|_| {})?;
    std::thread::sleep(Duration::from_millis(500));
    open_settings(&target)
}

/// Aynı klasördeki yan dosya yolu (`apexpanel.exe.tmp`, `apexpanel.exe.old`).
fn sidecar_path(target: &Path, suffix: &str) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Önceki yarım denemeden kalan geçici/.old dosyalarını sessizce temizler.
fn cleanup_sidecars(target: &Path) {
    let _ = std::fs::remove_file(sidecar_path(target, ".tmp"));
    let _ = std::fs::remove_file(sidecar_path(target, ".old"));
}

/// Eski exe'yi `.old` konumundan yerine geri koyar; rename olmazsa kopyalamayı dener.
fn restore_old(old: &Path, target: &Path) -> Result<(), String> {
    match std::fs::rename(old, target) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            std::fs::copy(old, target)
                .map_err(|copy_err| format!("{rename_err}; {copy_err}"))?;
            let _ = std::fs::remove_file(old);
            Ok(())
        }
    }
}

/// Hazır geçici dosyayı hedefle değiştirir: eski exe `.old`'a alınır, yenisi yerine konur.
/// Yer değiştirme başarısızsa eski exe geri konur, geçici dosya silinir ve hata döner.
fn commit_replacement(target: &Path, tmp: &Path, old: &Path) -> Result<(), String> {
    use crate::i18n::{locale, Locale};
    let _ = std::fs::remove_file(old);
    let had_target = target.exists();
    if had_target {
        if let Err(e) = std::fs::rename(target, old) {
            let _ = std::fs::remove_file(tmp);
            return Err(match locale() {
                Locale::En => format!("Could not replace executable: {e}"),
                Locale::ZhCn => format!("无法替换程序文件：{e}"),
                Locale::Tr => format!("Program değiştirilemedi: {e}"),
            });
        }
    }
    if let Err(e) = std::fs::rename(tmp, target) {
        let restore = if had_target {
            restore_old(old, target)
        } else {
            Ok(())
        };
        let _ = std::fs::remove_file(tmp);
        return match restore {
            Ok(()) => Err(match locale() {
                Locale::En => format!("Could not replace executable: {e}"),
                Locale::ZhCn => format!("无法替换程序文件：{e}"),
                Locale::Tr => format!("Program değiştirilemedi: {e}"),
            }),
            Err(re) => Err(match locale() {
                Locale::En => {
                    format!("Could not replace executable: {e}; could not restore previous version: {re}")
                }
                Locale::ZhCn => format!("无法替换程序文件：{e}；且无法恢复旧版本：{re}"),
                Locale::Tr => format!(
                    "Program değiştirilemedi: {e}; eski sürüm geri yüklenemedi: {re}"
                ),
            }),
        };
    }
    let _ = std::fs::remove_file(old);
    Ok(())
}

/// Yeni exe'yi aynı klasörde geçici ada kopyalar, boyutunu doğrular, sonra yer değiştirir.
/// Başarısızlıkta hedefteki eski exe korunur/geri gelir; geçici ve `.old` artıkları temizlenir.
fn replace_exe(source: &Path, target: &Path) -> Result<(), String> {
    use crate::i18n::{locale, pick, Locale};
    let tmp = sidecar_path(target, ".tmp");
    let old = sidecar_path(target, ".old");
    cleanup_sidecars(target);
    let copy_err = |e: std::io::Error| match locale() {
        Locale::En => format!("Could not copy executable: {e}"),
        Locale::ZhCn => format!("无法复制程序文件：{e}"),
        Locale::Tr => format!("Program kopyalanamadı: {e}"),
    };
    let expected = std::fs::metadata(source).map_err(copy_err)?.len();
    if let Err(e) = std::fs::copy(source, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(copy_err(e));
    }
    let copied = std::fs::metadata(&tmp).map(|m| m.len()).ok();
    if copied != Some(expected) {
        let _ = std::fs::remove_file(&tmp);
        return Err(pick(
            "Could not copy executable: file size check failed",
            "无法复制程序文件：文件大小校验失败",
            "Program kopyalanamadı: dosya boyutu doğrulanamadı",
        )
        .into());
    }
    commit_replacement(target, &tmp, &old)
}

fn spawn_background(target: &Path, dir: &Path) -> Result<(), String> {
    Command::new(target)
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not launch program: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法启动程序：{e}"),
            crate::i18n::Locale::Tr => format!("Program başlatılamadı: {e}"),
        })
}

/// Programı kurar `progress` adımlarıyla; kurulu exe yolunu döner (arka planı başlatır, `--ui` açmaz).
pub(crate) fn install_with(
    source: &Path,
    opts: &InstallOptions,
    progress: &dyn Fn(Phase),
) -> Result<PathBuf, String> {
    progress(Phase::Closing);
    let was_running = !other_processes().is_empty();
    close_running()?;

    progress(Phase::Copying);
    let dir = install_dir()?;
    let target = dir.join(EXE_NAME);
    std::fs::create_dir_all(&dir).map_err(|e| match crate::i18n::locale() {
        crate::i18n::Locale::En => format!("Could not create install folder: {e}"),
        crate::i18n::Locale::ZhCn => format!("无法创建安装目录：{e}"),
        crate::i18n::Locale::Tr => format!("Kurulum klasörü açılamadı: {e}"),
    })?;
    let same = matches!(
        (source.canonicalize(), target.canonicalize()),
        (Ok(a), Ok(b)) if a == b
    );
    if same {
        cleanup_sidecars(&target);
    } else if let Err(e) = replace_exe(source, &target) {
        // Eski exe yerinde kaldı; program çalışıyorduysa yeniden başlatılıp hata kullanıcıya döner.
        if was_running && target.exists() {
            let _ = spawn_background(&target, &dir);
        }
        return Err(e);
    }
    // İnternetten gelen dosya işareti kurulu kopyada kalmasın (SmartScreen).
    let _ = std::fs::remove_file(format!("{}:Zone.Identifier", target.display()));
    // Eski zip kurulumunun betikleri artık geçersiz.
    for old in ["kaldir.ps1", "kaldir.cmd"] {
        let _ = std::fs::remove_file(dir.join(old));
    }

    progress(Phase::Shortcuts);
    let mut errors = Vec::new();
    let start_menu_label = crate::i18n::pick(
        "Start Menu shortcut",
        "开始菜单快捷方式",
        "Başlat menüsü kısayolu",
    );
    let desktop_label = crate::i18n::pick(
        "Desktop shortcut",
        "桌面快捷方式",
        "Masaüstü kısayolu",
    );
    if opts.start_menu {
        if let Err(e) = shortcut_path().and_then(|path| {
            create_shortcut(&path, start_menu_label, &target, &dir)
        }) {
            errors.push(e);
        }
    } else if let Ok(link) = shortcut_path() {
        let _ = std::fs::remove_file(link);
    }
    if opts.desktop {
        if let Err(e) = desktop_shortcut_path().and_then(|path| {
            create_shortcut(&path, desktop_label, &target, &dir)
        }) {
            errors.push(e);
        }
    } else if let Ok(link) = desktop_shortcut_path() {
        let _ = std::fs::remove_file(link);
    }

    progress(Phase::Registering);
    if let Err(e) = register_uninstall(&target, &dir) {
        errors.push(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not write uninstall registry entry: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法写入卸载注册表项：{e}"),
            crate::i18n::Locale::Tr => format!("Kaldırma kaydı yazılamadı: {e}"),
        });
    }
    if let Err(e) = sync_installer_autostart(
        &config::app_dir().join("config.toml"),
        opts.autostart,
        &target,
        &mut autostart::Win32RunBackend,
    ) {
        errors.push(e);
    }
    // Kısayol/kayıt adımı hata verse de arka plan başlatılır.
    if let Err(e) = spawn_background(&target, &dir) {
        errors.push(e);
    }
    if let Some(e) = errors.into_iter().next() {
        return Err(e);
    }
    Ok(target)
}

/// `config.toml` ile `HKCU\...\Run` kaydını birlikte eşitler (kısayol hatalarından bağımsız):
/// `config.toml` güncellendiyse `Run` kaydı mutlaka denenir; `Run` başarısızsa `config.toml` eski baytlarına geri alınır.
fn sync_installer_autostart(
    cfg_path: &Path,
    want: bool,
    target: &Path,
    backend: &mut dyn autostart::RunBackend,
) -> Result<(), String> {
    let prev_bytes = std::fs::read(cfg_path).ok();
    apply_autostart_file(cfg_path, want)?;
    if let Err(e) = autostart::set_with(backend, want, target) {
        match prev_bytes {
            Some(bytes) => {
                let _ = std::fs::write(cfg_path, bytes);
            }
            None => {
                let _ = std::fs::remove_file(cfg_path);
            }
        }
        return Err(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not update Windows startup: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法更新开机启动项：{e}"),
            crate::i18n::Locale::Tr => format!("Açılışta başlatma ayarlanamadı: {e}"),
        });
    }
    Ok(())
}

fn uninstall() -> Result<(), String> {
    let title = crate::i18n::pick("ApexPanel Uninstall", "ApexPanel 卸载", "ApexPanel Kaldırma");
    let question = crate::i18n::pick(
        "Uninstall ApexPanel?\n\nYour settings and backups will be kept.",
        "确定卸载 ApexPanel？\n\n您的配置文件与备份将保留。",
        "ApexPanel kaldırılsın mı?\n\nAyarlarınız ve yedekler silinmez.",
    );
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
                crate::i18n::pick(
                    "ApexPanel has been uninstalled.\n\nSettings folder %APPDATA%\\ApexPanel was kept.",
                    "ApexPanel 已卸载。\n\n配置目录 %APPDATA%\\ApexPanel 已保留。",
                    "ApexPanel kaldırıldı.\n\nAyar klasörü %APPDATA%\\ApexPanel silinmedi.",
                ),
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
    use crate::i18n::{locale, Locale};
    let dir = install_dir()?;
    progress(UPhase::Closing);
    close_running()?;

    progress(UPhase::Shortcuts);
    autostart::set(false, &dir.join(EXE_NAME)).map_err(|e| match locale() {
        Locale::En => format!("Could not remove Windows startup entry: {e}"),
        Locale::ZhCn => format!("无法移除开机启动项：{e}"),
        Locale::Tr => format!("Açılışta başlatma kaydı silinemedi: {e}"),
    })?;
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
        return Err(match locale() {
            Locale::En => format!("Could not remove uninstall registry entry (error {rc})"),
            Locale::ZhCn => format!("无法删除卸载注册表项（错误码 {rc}）"),
            Locale::Tr => format!("Kaldırma kaydı silinemedi (hata {rc})"),
        });
    }

    progress(UPhase::Files);
    let mut settings_err = None;
    if opts.delete_settings {
        let settings_dir = config::app_dir();
        if !safe_settings_dir(&settings_dir) {
            settings_err = Some(match locale() {
                Locale::En => format!(
                    "Could not delete settings folder: unexpected path ({})",
                    settings_dir.display()
                ),
                Locale::ZhCn => {
                    format!("无法删除配置目录：路径异常（{}）", settings_dir.display())
                }
                Locale::Tr => format!(
                    "Ayar klasörü silinemedi: beklenmeyen yol ({})",
                    settings_dir.display()
                ),
            });
        } else {
            match std::fs::remove_dir_all(&settings_dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    settings_err = Some(match locale() {
                        Locale::En => format!("Could not delete settings folder: {e}"),
                        Locale::ZhCn => format!("无法删除配置目录：{e}"),
                        Locale::Tr => format!("Ayar klasörü silinemedi: {e}"),
                    })
                }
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
        .map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not launch program: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法启动程序：{e}"),
            crate::i18n::Locale::Tr => format!("Program başlatılamadı: {e}"),
        })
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
        .map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not remove install folder: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法删除安装目录：{e}"),
            crate::i18n::Locale::Tr => format!("Kurulum klasörü silinemedi: {e}"),
        })
}

fn create_shortcut(link: &Path, label: &str, target: &Path, dir: &Path) -> Result<(), String> {
    use crate::i18n::{locale, Locale};
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).map_err(|e| match locale() {
            Locale::En => format!("Could not open {label} folder: {e}"),
            Locale::ZhCn => format!("无法打开{label}所在目录：{e}"),
            Locale::Tr => format!("{label} konumu açılamadı: {e}"),
        })?;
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
        .map_err(|e| match locale() {
            Locale::En => format!("Could not create {label}: {e}"),
            Locale::ZhCn => format!("无法创建{label}：{e}"),
            Locale::Tr => format!("{label} oluşturulamadı: {e}"),
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(match locale() {
            Locale::En => format!("Could not create {label}"),
            Locale::ZhCn => format!("无法创建{label}"),
            Locale::Tr => format!("{label} oluşturulamadı"),
        })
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

/// Kapatılacak pencere türü: ayar penceresi (başlık `ApexPanel`) ya da hub (`ApexPanelHub`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowRole {
    Settings,
    Hub,
}

fn window_role(class: &str, title: &str, is_apex_exe: bool) -> Option<WindowRole> {
    if class == "ApexPanelHub" {
        Some(WindowRole::Hub)
    } else if title == "ApexPanel" && is_apex_exe {
        Some(WindowRole::Settings)
    } else {
        None
    }
}

fn is_apexpanel_image(path: &str) -> bool {
    let path = path.to_lowercase();
    path == EXE_NAME || path.ends_with(&format!("\\{EXE_NAME}"))
}

fn is_apexpanel_process(pid: u32) -> bool {
    pid != 0 && is_apexpanel_image(&winfront::image_path(pid))
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: hwnd EnumWindows'tan gelir; tampon yerel ve uzunluğu doğru verilir.
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    let n = n.max(0).min(buf.len() as i32) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: hwnd EnumWindows'tan gelir; tampon yerel ve uzunluğu doğru verilir.
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    let n = n.max(0).min(buf.len() as i32) as usize;
    String::from_utf16_lossy(&buf[..n])
}

struct SettingsClose {
    pids: Vec<u32>,
}

struct PidList(Vec<u32>);

/// Ayar pencerelerine `WM_CLOSE` gönderir ve süreç kimliklerini toplar.
unsafe extern "system" fn close_settings_window(hwnd: HWND, lp: LPARAM) -> i32 {
    // SAFETY: lp, `close_running` içindeki yerel `SettingsClose`'ü gösterir ve çağrı boyunca yaşar.
    let state = unsafe { &mut *(lp as *mut SettingsClose) };
    let class = window_class(hwnd);
    let title = window_title(hwnd);
    let mut pid = 0u32;
    if title == "ApexPanel" {
        // SAFETY: hwnd EnumWindows'tan geçerli pencere tutamacıdır.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    }
    let is_apex = title == "ApexPanel" && is_apexpanel_process(pid);
    if window_role(&class, &title, is_apex) == Some(WindowRole::Settings) {
        if pid != 0 && !state.pids.contains(&pid) {
            state.pids.push(pid);
        }
        // SAFETY: hwnd geçerli; PostMessageW iletiyi kuyruklar, başarısızlık zararsızdır.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    1
}

/// Hub pencerelerine `WM_CLOSE` gönderir.
unsafe extern "system" fn close_hub_window(hwnd: HWND, _: LPARAM) -> i32 {
    if window_role(&window_class(hwnd), "", false) == Some(WindowRole::Hub) {
        // SAFETY: hwnd geçerli; PostMessageW iletiyi kuyruklar, başarısızlık zararsızdır.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    1
}

/// Hub penceresine sahip süreç kimliklerini toplar (ayar süreçlerinden ayırmak için).
unsafe extern "system" fn collect_hub_window(hwnd: HWND, lp: LPARAM) -> i32 {
    // SAFETY: lp, `close_running` içindeki yerel `PidList`'i gösterir ve çağrı boyunca yaşar.
    let list = unsafe { &mut *(lp as *mut PidList) };
    if window_role(&window_class(hwnd), "", false) == Some(WindowRole::Hub) {
        let mut pid = 0u32;
        // SAFETY: hwnd EnumWindows'tan geçerli pencere tutamacıdır.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != 0 && !list.0.contains(&pid) {
            list.0.push(pid);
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

fn any_alive(pids: &[u32]) -> bool {
    if pids.is_empty() {
        return false;
    }
    let alive = other_processes();
    pids.iter().any(|pid| alive.contains(pid))
}

fn terminate_pids(pids: &[u32]) {
    for &pid in pids {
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
}

/// Önce ayar pencereleri kapatılıp süreçleri beklenir (bekleyen kayıt hub'a ulaşsın), sonra hub
/// kapatılır. Düzgün kapatma `CLOSE_WAIT` içinde bitmezse süreçler zorla sonlandırılır.
fn close_running() -> Result<(), String> {
    if other_processes().is_empty() {
        return Ok(());
    }
    let mut hub = PidList(Vec::new());
    // SAFETY: geri çağırım yalnızca bu çağrı süresince çalışır; `hub` çağrı boyunca yaşar.
    unsafe {
        EnumWindows(
            Some(collect_hub_window),
            &mut hub as *mut PidList as LPARAM,
        );
    }

    // 1) Ayar pencereleri önce kapanır; hub açıkken bekleyen 600 ms'lik kayıtlarını gönderebilirler.
    let mut settings = SettingsClose { pids: Vec::new() };
    // SAFETY: geri çağırım yalnızca bu çağrı süresince çalışır; `settings` çağrı boyunca yaşar.
    unsafe {
        EnumWindows(
            Some(close_settings_window),
            &mut settings as *mut SettingsClose as LPARAM,
        );
    }
    let mut settings_pids = settings.pids;
    for pid in other_processes() {
        if !hub.0.contains(&pid) && !settings_pids.contains(&pid) {
            settings_pids.push(pid);
        }
    }
    if !settings_pids.is_empty() {
        let start = Instant::now();
        while any_alive(&settings_pids) && start.elapsed() < CLOSE_WAIT {
            std::thread::sleep(Duration::from_millis(200));
        }
        if any_alive(&settings_pids) {
            let alive = other_processes();
            let stuck: Vec<u32> = settings_pids
                .into_iter()
                .filter(|pid| alive.contains(pid))
                .collect();
            terminate_pids(&stuck);
        }
    }

    // 2) Ayar süreçleri bittikten sonra hub kapatılır; eski sürüm (0.2.5) de aynı sınıf/başlığı kullanır.
    // SAFETY: geri çağırım yalnızca bu çağrı süresince çalışır; parametre kullanılmaz.
    unsafe { EnumWindows(Some(close_hub_window), 0) };
    let start = Instant::now();
    while !other_processes().is_empty() && start.elapsed() < CLOSE_WAIT {
        std::thread::sleep(Duration::from_millis(200));
    }
    terminate_pids(&other_processes());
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

    #[test]
    fn autostart_text_handles_indentation_bom_and_tables() {
        assert_eq!(
            set_autostart_text(
                Some("\u{FEFF}  autostart = false # yorum\r\nx = 1\r\n"),
                true
            )
            .as_deref(),
            Some("\u{FEFF}  autostart = true # yorum\r\nx = 1\r\n")
        );
        assert_eq!(
            set_autostart_text(Some("\tautostart=false\n"), true).as_deref(),
            Some("\tautostart=true\n")
        );
        assert_eq!(
            set_autostart_text(Some("  \"autostart\" = true\n"), false).as_deref(),
            Some("  \"autostart\" = false\n")
        );
        assert_eq!(
            set_autostart_text(Some("\u{FEFF}  autostart = false\n"), false),
            None
        );
        assert_eq!(
            set_autostart_text(Some("\u{FEFF}x = 1\n"), false).as_deref(),
            Some("\u{FEFF}autostart = false\nx = 1\n")
        );
        // Tablo içindeki aynı adlı anahtara dokunulmaz.
        assert_eq!(
            set_autostart_text(Some("x = 1\n[battery]\nautostart = true\n"), false).as_deref(),
            Some("autostart = false\nx = 1\n[battery]\nautostart = true\n")
        );
        assert_eq!(
            set_autostart_text(Some("x = 1\n[battery]\nautostart = true\n"), true),
            None
        );
        // Çok satırlı dizideki `[` tablo sanılmaz; sonraki kök satır bulunur.
        let multiline = "x = [\n  [1],\n]\nautostart = false\n";
        assert_eq!(
            set_autostart_text(Some(multiline), true).as_deref(),
            Some("x = [\n  [1],\n]\nautostart = true\n")
        );
    }

    #[test]
    fn autostart_text_never_adds_second_key() {
        for src in [
            "  autostart = true\n",
            "\u{FEFF}autostart = true\n",
            "\"autostart\" = true\n",
            "'autostart' = true\n",
        ] {
            let out = set_autostart_text(Some(src), false).unwrap();
            assert_eq!(out.matches("autostart").count(), 1, "{src:?} -> {out:?}");
            assert!(toml::from_str::<toml::Value>(&out).is_ok(), "{src:?}");
            // Satırın geri kalanı (yorumlar, sıra) korunur.
            let original = format!("{src}# yorum\r\n[battery]\nnotify = true\n");
            let edited = set_autostart_text(Some(&original), false).unwrap();
            assert!(edited.ends_with("# yorum\r\n[battery]\nnotify = true\n"));
        }
        // Bozuk tipteki ya da noktalı kök anahtar için ikinci anahtar eklenmez.
        assert_eq!(set_autostart_text(Some("autostart = 1\n"), false), None);
        assert_eq!(set_autostart_text(Some("autostart.x = 1\n"), false), None);
    }

    #[test]
    fn apply_autostart_file_keeps_broken_toml_untouched() {
        let t = TmpDir::new("autostart-broken");
        let path = t.0.join("config.toml");
        let bytes = b"autostart = [[[ bozuk\n\xc3\xa7";
        std::fs::write(&path, bytes).unwrap();
        let err = apply_autostart_file(&path, false).unwrap_err();
        assert!(err.starts_with("Ayar dosyası bozuk:"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!t.0.join("config.toml.tmp").exists());
    }

    #[test]
    fn apply_autostart_file_preserves_bom_comments_order_and_table() {
        let t = TmpDir::new("autostart-bom");
        let path = t.0.join("config.toml");
        let original = "\u{FEFF}# başlık\r\n  autostart = false # seçim\r\n[battery]\r\n  autostart = true\r\n";
        std::fs::write(&path, original).unwrap();
        apply_autostart_file(&path, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{FEFF}# başlık\r\n  autostart = true # seçim\r\n[battery]\r\n  autostart = true\r\n"
        );
        assert!(!t.0.join("config.toml.tmp").exists());
        // Noktalı anahtar zaten `autostart` kökü tanımlar; dosya değiştirilmez.
        let dotted = "autostart.x = 1\n# yorum\n";
        std::fs::write(&path, dotted).unwrap();
        apply_autostart_file(&path, false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), dotted);
    }

    #[test]
    fn replace_exe_swaps_and_cleans_sidecars() {
        let t = TmpDir::new("replace-ok");
        let source = t.0.join("new.exe");
        let target = t.0.join("apexpanel.exe");
        std::fs::write(&source, b"yeni-surum").unwrap();
        std::fs::write(&target, b"eski-surum").unwrap();
        std::fs::write(sidecar_path(&target, ".tmp"), b"yarim").unwrap();
        std::fs::write(sidecar_path(&target, ".old"), b"cok-eski").unwrap();
        replace_exe(&source, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"yeni-surum");
        assert_eq!(std::fs::read(&source).unwrap(), b"yeni-surum");
        assert!(!sidecar_path(&target, ".tmp").exists());
        assert!(!sidecar_path(&target, ".old").exists());
    }

    #[test]
    fn replace_exe_copy_failure_keeps_old_exe() {
        let t = TmpDir::new("replace-copy-fail");
        let source = t.0.join("yok.exe");
        let target = t.0.join("apexpanel.exe");
        std::fs::write(&target, b"eski-surum").unwrap();
        std::fs::write(sidecar_path(&target, ".tmp"), b"yarim").unwrap();
        std::fs::write(sidecar_path(&target, ".old"), b"cok-eski").unwrap();
        let err = replace_exe(&source, &target).unwrap_err();
        assert!(err.starts_with("Program kopyalanamadı:"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"eski-surum");
        assert!(!sidecar_path(&target, ".tmp").exists());
        assert!(!sidecar_path(&target, ".old").exists());
    }

    #[test]
    fn commit_replacement_restores_old_when_second_rename_fails() {
        let t = TmpDir::new("replace-swap-fail");
        let target = t.0.join("apexpanel.exe");
        std::fs::write(&target, b"eski-surum").unwrap();
        let tmp = sidecar_path(&target, ".tmp");
        let old = sidecar_path(&target, ".old");
        let err = commit_replacement(&target, &tmp, &old).unwrap_err();
        assert!(err.starts_with("Program değiştirilemedi:"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"eski-surum");
        assert!(!tmp.exists());
        assert!(!old.exists());
    }

    #[test]
    fn commit_replacement_handles_fresh_install_and_stale_old() {
        let t = TmpDir::new("replace-fresh");
        let target = t.0.join("apexpanel.exe");
        let tmp = sidecar_path(&target, ".tmp");
        let old = sidecar_path(&target, ".old");
        std::fs::write(&tmp, b"yeni-surum").unwrap();
        commit_replacement(&target, &tmp, &old).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"yeni-surum");

        // Eski bir denemeden kalan .old yeni kurulumu engellemez.
        std::fs::write(&old, b"artik").unwrap();
        std::fs::write(&tmp, b"daha-yeni").unwrap();
        commit_replacement(&target, &tmp, &old).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"daha-yeni");
        assert!(!old.exists());
        assert!(!tmp.exists());
    }

    #[test]
    fn autostart_choice_prefers_run_on_update_and_config_on_fresh() {
        let fresh = Existing::Fresh;
        let update = Existing::Update {
            from: Some("0.2.5".into()),
        };
        assert!(autostart_choice(&fresh, Some(false), None));
        assert!(!autostart_choice(&fresh, Some(true), Some(false)));
        assert!(autostart_choice(&fresh, None, Some(true)));
        // Güncellemede gerçek Run kaydı config'ten önceliklidir.
        assert!(autostart_choice(&update, Some(true), Some(false)));
        assert!(!autostart_choice(&update, Some(false), Some(true)));
        // Run kaydı okunamazsa config'e düşülür.
        assert!(!autostart_choice(&update, None, Some(false)));
        assert!(autostart_choice(&update, None, Some(true)));
        assert!(autostart_choice(&update, None, None));
    }

    #[test]
    fn setup_mutex_is_only_needed_for_real_modes() {
        assert!(setup_mutex_needed(SetupMode::Install { dry: None }));
        assert!(setup_mutex_needed(SetupMode::Uninstall {
            from_settings: false,
            dry: None,
        }));
        assert!(setup_mutex_needed(SetupMode::Uninstall {
            from_settings: true,
            dry: None,
        }));
        assert!(!setup_mutex_needed(SetupMode::Install {
            dry: Some(false)
        }));
        assert!(!setup_mutex_needed(SetupMode::Install { dry: Some(true) }));
        assert!(!setup_mutex_needed(SetupMode::Uninstall {
            from_settings: false,
            dry: Some(false),
        }));
        assert!(!setup_mutex_needed(SetupMode::Uninstall {
            from_settings: true,
            dry: Some(true),
        }));
    }

    #[test]
    fn window_role_handles_old_and_new_windows() {
        // 0.2.5 ve 0.3 aynı pencere sınıfı/başlığını kullanır.
        assert_eq!(
            window_role("ApexPanelHub", "ApexPanelHub", false),
            Some(WindowRole::Hub)
        );
        assert_eq!(
            window_role("SlintWindow", "ApexPanel", true),
            Some(WindowRole::Settings)
        );
        assert_eq!(window_role("SlintWindow", "ApexPanel", false), None);
        assert_eq!(window_role("Other", "ApexPanel", false), None);
        assert_eq!(
            window_role("Other", "ApexPanel", true),
            Some(WindowRole::Settings)
        );
        assert_eq!(window_role("ApexPanelHub", "ApexPanel", true), Some(WindowRole::Hub));
        assert!(is_apexpanel_image(
            r"c:\users\u\appdata\local\programs\apexpanel\apexpanel.exe"
        ));
        assert!(is_apexpanel_image(
            r"C:\Users\U\AppData\Local\Programs\ApexPanel\apexpanel.exe"
        ));
        assert!(!is_apexpanel_image(r"C:\Windows\System32\notepad.exe"));
    }

    #[test]
    fn sync_installer_autostart_couples_to_config_and_rolls_back_on_run_failure() {
        let t = TmpDir::new("inst-run-sync");
        let cfg_path = t.0.join("config.toml");
        let exe = Path::new(r"C:\Users\Test\AppData\Local\Programs\ApexPanel\apexpanel.exe");
        let initial = "# kullanıcı yorumu\nautostart = false\n";
        std::fs::write(&cfg_path, initial).unwrap();

        // Even after a prior non-fatal shortcut failure in the installer, `sync_installer_autostart`
        // updates both config.toml and Run entry together.
        let mut ok_run = autostart::fake::MemoryRun::default();
        sync_installer_autostart(&cfg_path, true, exe, &mut ok_run).unwrap();
        assert!(std::fs::read_to_string(&cfg_path).unwrap().contains("autostart = true"));
        assert!(ok_run.value.as_deref().unwrap().contains("--autostart"));

        // If Run registration fails, config.toml rolls back to its exact prior bytes (comments intact).
        let mut fail_run = autostart::fake::MemoryRun {
            value: None,
            fail_writes: true,
        };
        std::fs::write(&cfg_path, initial).unwrap();
        let err = crate::i18n::with_locale(crate::i18n::Locale::En, || {
            sync_installer_autostart(&cfg_path, true, exe, &mut fail_run).unwrap_err()
        });
        assert!(err.contains("Could not update Windows startup"), "{err}");
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), initial);
    }

    #[test]
    fn neon_p2_1_and_p2_4_localized_errors_and_installer_autostart_rollback() {
        let t = TmpDir::new("neon-p2-1-4");
        let broken_cfg = t.0.join("broken.toml");
        std::fs::write(&broken_cfg, "autostart = [[[ bozuk\n").unwrap();
        let exe = Path::new(r"C:\Users\Test\AppData\Local\Programs\ApexPanel\apexpanel.exe");

        // P2-1: Installer, device validation, and screen/backup errors localize in En and ZhCn while keeping Tr.
        crate::i18n::with_locale(crate::i18n::Locale::En, || {
            let err = apply_autostart_file(&broken_cfg, true).unwrap_err();
            assert!(
                err.starts_with("Settings file is corrupted:"),
                "expected English corrupted config error, got: {err}"
            );
            let m_err = crate::device::mouse::Want {
                debounce_ms: Some(99),
                ..Default::default()
            }
            .validate()
            .unwrap_err()
            .to_string();
            assert!(
                m_err.contains("debounce must be 0..=50"),
                "expected English mouse validation error, got: {m_err}"
            );
            let k_err = crate::device::keys::profile_codes(&crate::config::Profile {
                name: "Test".into(),
                keys: vec!["bad".into()],
                ..crate::config::Profile::default()
            })
            .unwrap_err()
            .to_string();
            assert!(k_err.contains("invalid button bindings"), "{k_err}");
        });
        crate::i18n::with_locale(crate::i18n::Locale::ZhCn, || {
            let err = apply_autostart_file(&broken_cfg, true).unwrap_err();
            assert!(
                err.starts_with("配置文件已损坏："),
                "expected Chinese corrupted config error, got: {err}"
            );
            let m_err = crate::device::mouse::Want {
                debounce_ms: Some(99),
                ..Default::default()
            }
            .validate()
            .unwrap_err()
            .to_string();
            assert!(
                m_err.contains("消抖时间必须在 0..=50 之间"),
                "expected Chinese mouse validation error, got: {m_err}"
            );
        });
        assert!(apply_autostart_file(&broken_cfg, true)
            .unwrap_err()
            .starts_with("Ayar dosyası bozuk:"));

        // P2-4: Rollback when disabling autostart (`want = false`) fails in RunBackend::delete,
        // and rollback removing newly created config.toml when no prior file existed.
        let existing_on = t.0.join("existing_on.toml");
        let on_bytes = "# keep comment\nautostart = true\n";
        std::fs::write(&existing_on, on_bytes).unwrap();
        let mut fail_del = autostart::fake::MemoryRun {
            value: Some(autostart::desired(exe)),
            fail_writes: true,
        };
        let del_err = crate::i18n::with_locale(crate::i18n::Locale::ZhCn, || {
            sync_installer_autostart(&existing_on, false, exe, &mut fail_del).unwrap_err()
        });
        assert!(del_err.contains("无法更新开机启动项"), "{del_err}");
        assert_eq!(std::fs::read_to_string(&existing_on).unwrap(), on_bytes);

        let fresh_cfg = t.0.join("fresh_missing.toml");
        let mut fail_new = autostart::fake::MemoryRun {
            value: None,
            fail_writes: true,
        };
        assert!(sync_installer_autostart(&fresh_cfg, false, exe, &mut fail_new).is_err());
        assert!(!fresh_cfg.exists(), "newly created config.toml must be removed on Run failure");
    }
}
