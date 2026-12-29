//! "Profiller" sayfasının Slint ↔ `EditState` bağlantısı: profil listesi, oyun bağları, geçiş
//! gecikmesi. Düzenlemeler yerel config'i değiştirir ve `dirty` yapar; kayıt kendiliğinden olur.
//! Yalnızca "sabitle" ve "şimdi uygula" hemen boruya gider (kaydedilmiş config üzerinde çalışır).

use super::{filedlg, keys_page, model, AppWindow, GameRow, ProfileRow, ProfilesState, Shell};
use crate::ipc::PipeRequest;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

const DIALOG_NEW: i32 = 1;
const DIALOG_COPY: i32 = 2;
const DIALOG_RENAME: i32 = 3;
const DIALOG_DELETE: i32 = 4;

thread_local! {
    /// Sil/kopyala/yeniden adlandır kutusu açılırken seçili olan profil: kutu açıkken seçim
    /// değişse bile işlem kutuda adı geçen profile uygulanır.
    static DIALOG_TARGET: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Profil kutusunu kapatır (seçim ya da config değişince hedef geçersiz olur).
pub fn close_dialog(win: &AppWindow) {
    DIALOG_TARGET.with(|t| *t.borrow_mut() = None);
    win.global::<ProfilesState>().set_dialog_mode(0);
}

const SAVE_FIRST: &str =
    "Kaydedilmemiş değişiklik var: uygulanmasını bekleyin (ekran ayarları için \"Kaydet\").";

fn unsaved_blocks(sh: &Shell) -> bool {
    let dirty = sh.state.borrow().dirty;
    if dirty {
        sh.info(
            crate::i18n::pick(
                "You have unsaved changes: wait for auto-save (or click \"Save\" for screen edits).",
                "存在未保存的修改：请等待自动保存完成（屏幕修改请点击“保存”）。",
                SAVE_FIRST,
            ),
            true,
        );
    }
    dirty
}

fn selected_name(sh: &Shell) -> Option<String> {
    let st = sh.state.borrow();
    st.profile().map(|p| p.name.clone())
}

fn set_dialog(win: &AppWindow, mode: i32, title: &str, text: &str) {
    let g = win.global::<ProfilesState>();
    g.set_dialog_error("".into());
    g.set_dialog_title(title.into());
    g.set_dialog_text(text.into());
    g.set_dialog_mode(mode);
}

/// Adı en fazla 32 karaktere keser (kopya adı önerisi için).
fn truncate_name(s: String) -> String {
    s.chars().take(32).collect()
}

fn open_dialog(sh: &Rc<Shell>, mode: i32) {
    use crate::i18n::{locale, pick, Locale};
    let Some(win) = sh.win.upgrade() else { return };
    let sel = selected_name(sh);
    DIALOG_TARGET.with(|t| *t.borrow_mut() = sel.clone());
    let Some(sel) = sel else {
        if mode == DIALOG_NEW {
            set_dialog(
                &win,
                mode,
                pick("New profile name:", "新配置名称：", "Yeni profilin adı:"),
                "",
            );
        }
        return;
    };
    match mode {
        DIALOG_NEW => set_dialog(
            &win,
            mode,
            pick(
                "New profile name (starts with default settings):",
                "新配置名称（以默认参数创建）：",
                "Yeni profilin adı (varsayılan ayarlarla açılır):",
            ),
            "",
        ),
        DIALOG_COPY => {
            let (title, suggested) = match locale() {
                Locale::En => (
                    format!("Name for copy of \"{sel}\":"),
                    truncate_name(format!("{sel} copy")),
                ),
                Locale::ZhCn => (
                    format!("“{sel}”副本的名称："),
                    truncate_name(format!("{sel} 副本")),
                ),
                Locale::Tr => (
                    format!("\"{sel}\" profilinin kopyası için ad:"),
                    truncate_name(format!("{sel} kopya")),
                ),
            };
            set_dialog(&win, mode, &title, &suggested);
        }
        DIALOG_RENAME => {
            let title = match locale() {
                Locale::En => format!("New name for \"{sel}\":"),
                Locale::ZhCn => format!("“{sel}”的新名称："),
                Locale::Tr => format!("\"{sel}\" profilinin yeni adı:"),
            };
            set_dialog(&win, mode, &title, &sel);
        }
        DIALOG_DELETE => {
            let n = sh
                .state
                .borrow()
                .cfg
                .games
                .iter()
                .filter(|g| g.profile == sel)
                .count();
            let t = match locale() {
                Locale::En if n > 0 => {
                    format!("Delete profile \"{sel}\"? {n} bound game(s) will also be removed.")
                }
                Locale::En => format!("Delete profile \"{sel}\"?"),
                Locale::ZhCn if n > 0 => {
                    format!("确定删除配置“{sel}”？关联的 {n} 个程序绑定也将一并移除。")
                }
                Locale::ZhCn => format!("确定删除配置“{sel}”？"),
                Locale::Tr if n > 0 => {
                    format!("\"{sel}\" profili silinsin mi? Ona bağlı {n} oyun bağı da silinir.")
                }
                Locale::Tr => format!("\"{sel}\" profili silinsin mi?"),
            };
            set_dialog(&win, mode, &t, "");
        }
        _ => {}
    }
}

fn confirm_dialog(sh: &Rc<Shell>, text: &str) {
    let Some(win) = sh.win.upgrade() else { return };
    let g = win.global::<ProfilesState>();
    let mode = g.get_dialog_mode();
    let sel = DIALOG_TARGET.with(|t| t.borrow().clone());
    let res: Result<(), String> = {
        let mut st = sh.state.borrow_mut();
        match (mode, sel.as_deref()) {
            (DIALOG_NEW, _) => st.create_profile(text, None),
            (DIALOG_COPY, Some(s)) => st.create_profile(text, Some(s)),
            (DIALOG_RENAME, Some(s)) => st.rename_profile(s, text),
            (DIALOG_DELETE, Some(s)) => st.delete_profile(s).map(|_| ()),
            _ => return,
        }
    };
    match res {
        Ok(()) => {
            close_dialog(&win);
            keys_page::reset_transient(&win);
            sh.refresh_all();
        }
        Err(e) => g.set_dialog_error(e.into()),
    }
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<ProfilesState>();
    g.set_profiles(ModelRc::new(VecModel::<ProfileRow>::default()));
    g.set_games(ModelRc::new(VecModel::<GameRow>::default()));

    let s = sh.clone();
    g.on_profile_selected(move |i| s.select_profile(i));
    let s = sh.clone();
    g.on_dialog_opened(move |mode| open_dialog(&s, mode));
    let s = sh.clone();
    g.on_dialog_confirmed(move |text| confirm_dialog(&s, text.as_str()));

    let s = sh.clone();
    g.on_default_clicked(move || {
        if let Some(sel) = selected_name(&s) {
            s.state.borrow_mut().set_default(&sel);
            s.refresh_all();
        } else {
            // Seçim yoksa toggle'ın gösterdiği durum gerçek duruma döner.
            s.refresh_all();
        }
    });

    let s = sh.clone();
    g.on_pin_clicked(move || {
        if let Some(sel) = selected_name(&s) {
            send_pin(&s, Some(sel));
        } else {
            // Seçim yoksa toggle'ın gösterdiği durum gerçek duruma döner.
            s.refresh_all();
        }
    });
    let s = sh.clone();
    g.on_unpin_clicked(move || {
        send_pin(&s, None);
    });

    let s = sh.clone();
    g.on_apply_clicked(move || {
        if let Some(sel) = selected_name(&s) {
            apply_profile(&s, sel);
        }
    });

    let s = sh.clone();
    // Sayfada yalnızca seçili profilin oyunları görünür; oyun exe adına göre bulunur.
    g.on_game_removed(move |exe| {
        {
            let mut st = s.state.borrow_mut();
            if st
                .cfg
                .games
                .iter()
                .any(|g| g.exe.eq_ignore_ascii_case(exe.as_str()))
            {
                model::unbind_game(&mut st.cfg, exe.as_str());
                st.dirty = true;
            }
        }
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_game_pick_clicked(move || {
        let Some(sel) = selected_name(&s) else { return };
        let Some(path) = filedlg::pick_exe(filedlg::active_window()) else {
            return;
        };
        let res = {
            let mut st = s.state.borrow_mut();
            let r = model::bind_game(&mut st.cfg, &path, &sel);
            if r.is_ok() {
                st.dirty = true;
            }
            r
        };
        match res {
            Ok(()) => {
                s.info("", false);
                s.refresh_all();
            }
            Err(e) => s.info(e, true),
        }
    });

    let s = sh.clone();
    g.on_switch_delay_changed(move |v| {
        s.clear_spin_if(&model::SpinTarget::SwitchDelay);
        s.state.borrow_mut().set_switch_delay(v.max(0) as u32);
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_switch_delay_draft(move |text| {
        s.set_spin_draft(
            model::SpinTarget::SwitchDelay,
            text.as_str(),
            model::SWITCH_DELAY_RANGE.0 as i32,
            model::SWITCH_DELAY_RANGE.1 as i32,
        );
    });
}

/// Seçili ya da adı verilen profili hemen fareye uygular; kaydedilmemiş değişiklik varsa engeller.
pub(super) fn apply_profile(sh: &Rc<Shell>, name: String) {
    if unsaved_blocks(sh) || name.is_empty() {
        return;
    }
    let label = name.clone();
    sh.request(
        PipeRequest::ApplyProfile { name },
        move |sh, res| match Shell::ok_data(res) {
            Ok(_) => {
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Applied profile \"{label}\"."),
                    crate::i18n::Locale::ZhCn => format!("已应用配置“{label}”。"),
                    crate::i18n::Locale::Tr => format!("\"{label}\" profili uygulandı."),
                };
                sh.info(msg, false);
            }
            Err(e) => {
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not apply profile: {e}"),
                    crate::i18n::Locale::ZhCn => format!("无法应用配置：{e}"),
                    crate::i18n::Locale::Tr => format!("Profil uygulanamadı: {e}"),
                };
                sh.info(msg, true);
            }
        },
    );
}

/// `pin` isteğini gönderir; başarıda yerel ve kaydedilmiş config'in sabit profili güncellenir
/// (hub zaten kaydetti, `dirty` değişmez). Başarısızlıkta ya da kirli durumda toggle geri döner.
pub(super) fn send_pin(sh: &Rc<Shell>, name: Option<String>) {
    if unsaved_blocks(sh) {
        sh.refresh_all();
        return;
    }
    let sent = name.clone();
    sh.request(
        PipeRequest::Pin { name },
        move |sh, res| match Shell::ok_data(res) {
            Ok(_) => {
                sh.state.borrow_mut().apply_pin(sent.clone());
                sh.refresh_all();
                match sent {
                    Some(n) => {
                        let msg = match crate::i18n::locale() {
                            crate::i18n::Locale::En => format!("Pinned profile \"{n}\"."),
                            crate::i18n::Locale::ZhCn => format!("已固定配置“{n}”。"),
                            crate::i18n::Locale::Tr => format!("\"{n}\" profili sabitlendi."),
                        };
                        sh.info(msg, false);
                    }
                    None => sh.info(
                        crate::i18n::pick("Unpinned profile.", "已取消固定配置。", "Sabitleme kaldırıldı."),
                        false,
                    ),
                }
            }
            Err(e) => {
                sh.refresh_all();
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not pin profile: {e}"),
                    crate::i18n::Locale::ZhCn => format!("无法固定配置：{e}"),
                    crate::i18n::Locale::Tr => format!("Sabitlenemedi: {e}"),
                };
                sh.info(msg, true);
            }
        },
    );
}

fn subline(cfg: &crate::config::Config, name: &str) -> String {
    use crate::i18n::{locale, pick, Locale};
    let mut parts: Vec<String> = Vec::new();
    if cfg.default_profile == name {
        parts.push(pick("Default", "默认", "Varsayılan").into());
    }
    if cfg.pinned_profile.as_deref() == Some(name) {
        parts.push(pick("Pinned", "已固定", "Sabit").into());
    }
    let n = cfg.games.iter().filter(|g| g.profile == name).count();
    if n > 0 {
        parts.push(match locale() {
            Locale::En => format!("{n} app(s)"),
            Locale::ZhCn => format!("{n} 个程序"),
            Locale::Tr => format!("{n} oyun"),
        });
    }
    if parts.is_empty() {
        parts.push(pick("No bound apps", "未绑定程序", "Oyun eklenmemiş").into());
    }
    parts.join(" · ")
}

/// Durumu arayüze yazar. `active_profile` farede şu an etkin olan profil (yoksa boş).
pub fn refresh(win: &AppWindow, st: &model::EditState, active_profile: &str, loaded: bool) {
    let g = win.global::<ProfilesState>();
    let cfg = &st.cfg;
    let names = st.profile_names();
    g.set_loaded(loaded);
    g.set_ready(!names.is_empty());

    let rows: Vec<ProfileRow> = cfg
        .profiles
        .iter()
        .map(|p| ProfileRow {
            name: crate::i18n::display_profile_name(&p.name, &names).into(),
            subline: subline(cfg, &p.name).into(),
            is_active: active_profile == p.name,
        })
        .collect();
    super::sync_model(g.get_profiles(), &rows);

    let sel = names.iter().position(|n| *n == st.selected);
    let shown_sel = if st.selected.is_empty() {
        ""
    } else {
        crate::i18n::display_profile_name(&st.selected, &names)
    };
    let shown_def = if cfg.default_profile.is_empty() {
        ""
    } else {
        crate::i18n::display_profile_name(&cfg.default_profile, &names)
    };
    g.set_selected_index(sel.map_or(-1, |i| i as i32));
    g.set_selected_name(shown_sel.into());
    g.set_selected_is_default(sel.is_some() && cfg.default_profile == st.selected);
    g.set_selected_is_pinned(
        sel.is_some() && cfg.pinned_profile.as_deref() == Some(st.selected.as_str()),
    );
    g.set_selected_on_mouse(
        sel.is_some() && !active_profile.is_empty() && active_profile == st.selected,
    );
    g.set_default_name(shown_def.into());
    g.set_default_hint(super::view::default_hint(shown_def).into());

    let games: Vec<GameRow> = cfg
        .games
        .iter()
        .filter(|b| sel.is_some() && b.profile == st.selected)
        .map(|b| GameRow {
            exe: b.exe.as_str().into(),
        })
        .collect();
    super::sync_model(g.get_games(), &games);

    g.set_switch_delay(cfg.switch_delay_ms as i32);
}
