#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod autostart;
#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod logic;

use std::ptr::null;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn main() {
    let name: Vec<u16> = "Local\\ApexPanel-Arka\0".encode_utf16().collect();
    // SAFETY: ad sıfır sonlandırmalı; tutamaç süreç sonuna dek bilerek açık tutulur.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    // SAFETY: CreateMutexW'den hemen sonra çağrılır.
    if handle.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    let path = config::app_dir().join("config.toml");
    let (cfg, _outcome) = config::Config::load(&path);
    if let Ok(exe) = std::env::current_exe() {
        let _ = autostart::set(cfg.autostart, &exe);
    }
}
