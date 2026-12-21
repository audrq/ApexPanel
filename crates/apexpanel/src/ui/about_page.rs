//! "Yedek ve hakkında" sayfasının Slint ↔ `Shell` bağlantısı: yedek etiketi, yedekten geri
//! yükleme, sürüm bilgisi, arka planı başlatma ve açılışta başlatma.

use super::{model, AboutState, AppWindow, Shell, ShellState};
use crate::ipc::PipeRequest;
use slint::ComponentHandle;
use std::rc::Rc;

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<AboutState>();
    g.set_version(env!("CARGO_PKG_VERSION").into());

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
                Err(e) => sh.info(format!("Yedek geri yüklenemedi: {e}"), true),
                Ok(d) => {
                    let warnings: Vec<String> = d
                        .get("warnings")
                        .and_then(|w| serde_json::from_value(w.clone()).ok())
                        .unwrap_or_default();
                    if warnings.is_empty() {
                        sh.info("Yedek geri yüklendi", false);
                    } else {
                        sh.info(
                            format!("Yedek geri yüklendi. {}", warnings.join(" · ")),
                            false,
                        );
                    }
                }
            }
        });
    });

    let s = sh.clone();
    g.on_start_background_clicked(move || {
        match std::env::current_exe().map_err(|e| format!("Program yolu bulunamadı: {e}")) {
            Ok(exe) => match std::process::Command::new(exe).spawn() {
                Ok(_) => s.info("Arka plan başlatılıyor…", false),
                Err(e) => s.info(format!("Arka plan başlatılamadı: {e}"), true),
            },
            Err(e) => s.info(e, true),
        }
    });

    let s = sh.clone();
    g.on_autostart_toggled(move |on| {
        s.state.borrow_mut().set_autostart(on);
        s.refresh_all();
    });
}

/// Yedek etiketini ve arka plan durumunu arayüze yazar.
pub fn refresh(win: &AppWindow, st: &model::EditState) {
    let g = win.global::<AboutState>();
    let label = model::backup_label(st.cfg.backup_path.as_deref());
    if g.get_backup_label().as_str() != label.as_str() {
        g.set_backup_label(label.into());
    }
    g.set_background_running(win.global::<ShellState>().get_background_running());
    g.set_autostart(st.cfg.autostart);
}
