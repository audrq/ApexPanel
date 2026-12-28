//! "Uygulama" sayfasının Slint ↔ `Shell` bağlantısı: açılışta başlatma, arka planı başlatma,
//! yedek etiketi ve geri yükleme, kaldırma sihirbazını başlatma.

use super::{model, AboutState, AppWindow, Shell};
use crate::ipc::PipeRequest;
use slint::ComponentHandle;
use std::rc::Rc;

#[cfg(debug_assertions)]
const UNINSTALL_ARG: &str = "--kaldir-deneme";
#[cfg(not(debug_assertions))]
const UNINSTALL_ARG: &str = "--kaldir";

fn uninstall_args() -> [&'static str; 2] {
    [UNINSTALL_ARG, "--ayardan"]
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<AboutState>();

    let s = sh.clone();
    g.on_restore_confirmed(move || {
        let Some(win) = s.win.upgrade() else { return };
        let g = win.global::<AboutState>();
        if g.get_restoring() {
            return;
        }
        g.set_restoring(true);
        s.request(PipeRequest::RestoreBackup, |sh, res| {
            if let Some(win) = sh.win.upgrade() {
                win.global::<AboutState>().set_restoring(false);
            }
            match Shell::ok_data(res) {
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not restore backup: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法从备份恢复：{e}"),
                        crate::i18n::Locale::Tr => format!("Yedek geri yüklenemedi: {e}"),
                    };
                    sh.info(msg, true);
                }
                Ok(d) => {
                    let warnings: Vec<String> = d
                        .get("warnings")
                        .and_then(|w| serde_json::from_value(w.clone()).ok())
                        .unwrap_or_default();
                    let ok = crate::i18n::pick(
                        "Backup restored",
                        "已从备份恢复",
                        "Yedek geri yüklendi",
                    );
                    if warnings.is_empty() {
                        sh.info(ok, false);
                    } else {
                        sh.info(format!("{ok}. {}", warnings.join(" · ")), false);
                    }
                }
            }
        });
    });

    let s = sh.clone();
    g.on_start_background_clicked(move || {
        let exe_res = std::env::current_exe().map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Executable path not found: {e}"),
            crate::i18n::Locale::ZhCn => format!("未找到程序路径：{e}"),
            crate::i18n::Locale::Tr => format!("Program yolu bulunamadı: {e}"),
        });
        match exe_res {
            Ok(exe) => match std::process::Command::new(exe).spawn() {
                Ok(_) => s.info(
                    crate::i18n::pick(
                        "Starting background service…",
                        "正在启动后台服务…",
                        "Arka plan başlatılıyor…",
                    ),
                    false,
                ),
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not start background service: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法启动后台服务：{e}"),
                        crate::i18n::Locale::Tr => format!("Arka plan başlatılamadı: {e}"),
                    };
                    s.info(msg, true);
                }
            },
            Err(e) => s.info(e, true),
        }
    });

    let s = sh.clone();
    g.on_autostart_toggled(move |on| {
        s.state.borrow_mut().set_autostart(on);
        s.refresh_all();
    });

    let s = sh.clone();
    g.on_autostart_silent_toggled(move |on| {
        s.state.borrow_mut().set_autostart_silent(on);
        s.refresh_all();
    });

    let s = sh.clone();
    g.on_language_selected(move |idx| {
        s.select_language(crate::i18n::LanguagePref::from_index(idx));
    });

    let s = sh.clone();
    g.on_uninstall_clicked(move || {
        let exe_res = std::env::current_exe().map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Executable path not found: {e}"),
            crate::i18n::Locale::ZhCn => format!("未找到程序路径：{e}"),
            crate::i18n::Locale::Tr => format!("Program yolu bulunamadı: {e}"),
        });
        match exe_res {
            Ok(exe) => match std::process::Command::new(exe)
                .args(uninstall_args())
                .spawn()
            {
                Ok(_) => {}
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not launch uninstaller: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法启动卸载向导：{e}"),
                        crate::i18n::Locale::Tr => format!("Kaldırma sihirbazı başlatılamadı: {e}"),
                    };
                    s.info(msg, true);
                }
            },
            Err(e) => s.info(e, true),
        }
    });
}

/// Yedek etiketini, dili ve açılışta başlatma durumunu arayüze yazar.
pub fn refresh(win: &AppWindow, st: &model::EditState) {
    let g = win.global::<AboutState>();
    let raw_label = model::backup_label(st.cfg.backup_path.as_deref());
    let label = if st.cfg.backup_path.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Last backup: {raw_label}"),
            crate::i18n::Locale::ZhCn => format!("最近备份：{raw_label}"),
            crate::i18n::Locale::Tr => format!("Son yedek: {raw_label}"),
        }
    } else {
        raw_label
    };
    if g.get_backup_label().as_str() != label.as_str() {
        g.set_backup_label(label.into());
    }
    g.set_autostart(st.cfg.autostart);
    g.set_autostart_silent(st.cfg.autostart_silent);
    g.set_language_index(st.cfg.language.index());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_args_match_build_mode() {
        #[cfg(debug_assertions)]
        assert_eq!(uninstall_args(), ["--kaldir-deneme", "--ayardan"]);
        #[cfg(not(debug_assertions))]
        assert_eq!(uninstall_args(), ["--kaldir", "--ayardan"]);
    }
}
