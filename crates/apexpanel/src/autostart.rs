//! Windows startup registration (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
//!
//! Writes `"\"<exe>\" --autostart"` so user logon launches can be distinguished from manual or
//! installer background spawns. Registry operations go through `RunBackend` so unit tests never
//! touch the real Windows registry.

use std::io;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

use crate::wide;

const SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "ApexPanel";
pub const AUTOSTART_ARG: &str = "--autostart";

pub fn desired(exe: &Path) -> String {
    format!("\"{}\" {AUTOSTART_ARG}", exe.display())
}

fn legacy_desired(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Parses a `Run` command string into `(exe_path, has_autostart_arg)`, supporting paths with spaces.
pub fn parse_run_command(raw: &str) -> Option<(&str, bool)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = &rest[..end];
        let args = rest[end + 1..].trim();
        let has_flag = args.split_whitespace().any(|a| a == AUTOSTART_ARG);
        return (!exe.is_empty()).then_some((exe, has_flag));
    }
    if let Some(exe) = s.strip_suffix(AUTOSTART_ARG).map(str::trim_end) {
        return (!exe.is_empty()).then_some((exe, true));
    }
    Some((s, false))
}

fn same_win_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

pub trait RunBackend {
    fn read(&self) -> Option<String>;
    fn write(&mut self, value: &str) -> io::Result<()>;
    fn delete(&mut self) -> io::Result<()>;
}

pub struct Win32RunBackend;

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
    // SAFETY: local null-terminated subkey buffer outlives the call.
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

impl RunBackend for Win32RunBackend {
    fn read(&self) -> Option<String> {
        let Ok(key) = open(KEY_QUERY_VALUE) else {
            return None;
        };
        let name = wide(VALUE);
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` is writable for `size` bytes.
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
        // SAFETY: `key` was opened in this function.
        unsafe { RegCloseKey(key) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let n = (size as usize / 2).min(buf.len());
        let got = String::from_utf16_lossy(&buf[..n]);
        Some(got.trim_end_matches('\0').to_string())
    }

    fn write(&mut self, value: &str) -> io::Result<()> {
        let key = open(KEY_SET_VALUE)?;
        let name = wide(VALUE);
        let data = wide(value);
        // SAFETY: `key` is open; `data` is null-terminated UTF-16 with exact byte length.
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
        // SAFETY: `key` was opened in this function.
        unsafe { RegCloseKey(key) };
        check(rc)
    }

    fn delete(&mut self) -> io::Result<()> {
        let key = open(KEY_SET_VALUE)?;
        let name = wide(VALUE);
        // SAFETY: `key` is open and `name` is null-terminated.
        let rc = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        // SAFETY: `key` was opened in this function.
        unsafe { RegCloseKey(key) };
        if rc == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(rc)
        }
    }
}

pub fn is_set_with(backend: &dyn RunBackend, exe: &Path) -> bool {
    backend
        .read()
        .and_then(|v| {
            let (path_str, has_flag) = parse_run_command(&v)?;
            Some(has_flag && same_win_path(Path::new(path_str), exe))
        })
        .unwrap_or(false)
}

/// Matches either the current `"\"<exe>\" --autostart"` entry or a legacy `"\"<exe>\""` entry.
pub fn is_set_or_legacy_with(backend: &dyn RunBackend, exe: &Path) -> bool {
    backend
        .read()
        .is_some_and(|v| {
            parse_run_command(&v).is_some_and(|(p, _)| same_win_path(Path::new(p), exe))
                || v == legacy_desired(exe)
        })
}

pub fn set_with(backend: &mut dyn RunBackend, enabled: bool, exe: &Path) -> io::Result<()> {
    if enabled {
        if is_set_with(backend, exe) {
            return Ok(());
        }
        backend.write(&desired(exe))
    } else {
        backend.delete()
    }
}

/// Startup sync: writes when missing, when target `.exe` no longer exists, or when upgrading a
/// legacy flagless `Run` entry pointing to this exact `.exe` (leaving a working installed path
/// untouched when a portable copy runs elsewhere).
fn needs_write(current: Option<&str>, exe: &Path, exists: impl Fn(&Path) -> bool) -> bool {
    let Some((path_str, has_flag)) = current.and_then(parse_run_command) else {
        return true;
    };
    let recorded = Path::new(path_str);
    if !exists(recorded) {
        return true;
    }
    !has_flag && same_win_path(recorded, exe)
}

pub fn sync_with(
    backend: &mut dyn RunBackend,
    enabled: bool,
    exe: &Path,
    exists: impl Fn(&Path) -> bool,
) -> io::Result<()> {
    if enabled && !needs_write(backend.read().as_deref(), exe, exists) {
        return Ok(());
    }
    set_with(backend, enabled, exe)
}

pub fn set(enabled: bool, exe: &Path) -> io::Result<()> {
    set_with(&mut Win32RunBackend, enabled, exe)
}

pub fn sync(enabled: bool, exe: &Path) -> io::Result<()> {
    sync_with(&mut Win32RunBackend, enabled, exe, |p| p.exists())
}

#[cfg(test)]
pub fn is_set(exe: &Path) -> bool {
    is_set_with(&Win32RunBackend, exe)
}

pub fn is_set_or_legacy(exe: &Path) -> bool {
    is_set_or_legacy_with(&Win32RunBackend, exe)
}

#[cfg(test)]
pub mod fake {
    use super::*;

    #[derive(Default)]
    pub struct MemoryRun {
        pub value: Option<String>,
        pub fail_writes: bool,
    }

    impl RunBackend for MemoryRun {
        fn read(&self) -> Option<String> {
            self.value.clone()
        }

        fn write(&mut self, value: &str) -> io::Result<()> {
            if self.fail_writes {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "access denied"));
            }
            self.value = Some(value.to_string());
            Ok(())
        }

        fn delete(&mut self) -> io::Result<()> {
            if self.fail_writes {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "access denied"));
            }
            self.value = None;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::MemoryRun;
    use super::*;

    #[test]
    fn startup_keeps_a_working_entry() {
        let installed = Path::new(r"C:\Users\Test User\AppData\Local\Programs\ApexPanel\apexpanel.exe");
        let portable = Path::new(r"D:\Portable Tools\apexpanel.exe");

        let mut run = MemoryRun::default();
        // Missing -> writes quoted path with --autostart (preserving spaces).
        sync_with(&mut run, true, installed, |_| true).unwrap();
        assert_eq!(
            run.value.as_deref(),
            Some(r#""C:\Users\Test User\AppData\Local\Programs\ApexPanel\apexpanel.exe" --autostart"#)
        );
        assert!(is_set_with(&run, installed));

        // Portable copy running from another directory preserves working installed Run entry.
        sync_with(&mut run, true, portable, |p| p == installed).unwrap();
        assert!(is_set_with(&run, installed));

        // Legacy entry without --autostart for the same exe upgrades in-place to --autostart.
        run.value = Some(format!("\"{}\"", installed.display()));
        assert!(is_set_or_legacy_with(&run, installed));
        assert!(!is_set_with(&run, installed));
        sync_with(&mut run, true, installed, |_| true).unwrap();
        assert!(is_set_with(&run, installed));

        // Stale entry pointing to deleted exe is replaced.
        sync_with(&mut run, true, portable, |_| false).unwrap();
        assert!(is_set_with(&run, portable));

        // Disabling removes entry regardless of path.
        set_with(&mut run, false, installed).unwrap();
        assert_eq!(run.value, None);
    }

    #[test]
    #[ignore]
    fn real_registry_roundtrip() {
        let exe = Path::new(r"C:\ApexPanel-test\apexpanel.exe");
        set(true, exe).unwrap();
        assert!(is_set(exe));
        set(false, exe).unwrap();
        assert!(!is_set(exe));
    }
}
