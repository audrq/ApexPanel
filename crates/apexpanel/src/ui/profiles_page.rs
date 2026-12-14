//! "Profiller" sayfasının Slint ↔ `EditState` bağlantısı: profil listesi, oyun bağları, geçiş
//! gecikmesi. Düzenlemeler yerel config'i değiştirir ve `dirty` yapar; kayıt kendiliğinden olur.
//! Yalnızca "sabitle" ve "şimdi uygula" hemen boruya gider (kaydedilmiş config üzerinde çalışır).

use super::{filedlg, keys_page, model, AppWindow, GameRow, ProfileRow, ProfilesState, Shell};
use crate::ipc::PipeRequest;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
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

/// Kaydedilmemiş değişiklik varsa uyarı verip `true` döner.
fn unsaved_blocks(sh: &Shell) -> bool {
    let dirty = sh.state.borrow().dirty;
    if dirty {
        sh.info(SAVE_FIRST, true);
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
    let Some(win) = sh.win.upgrade() else { return };
    let sel = selected_name(sh);
    DIALOG_TARGET.with(|t| *t.borrow_mut() = sel.clone());
    let Some(sel) = sel else {
        if mode == DIALOG_NEW {
            set_dialog(&win, mode, "Yeni profilin adı:", "");
        }
        return;
    };
    match mode {
        DIALOG_NEW => set_dialog(
            &win,
            mode,
            "Yeni profilin adı (varsayılan ayarlarla açılır):",
            "",
        ),
        DIALOG_COPY => set_dialog(
            &win,
            mode,
            &format!("\"{sel}\" profilinin kopyası için ad:"),
            &truncate_name(format!("{sel} kopya")),
        ),
        DIALOG_RENAME => set_dialog(&win, mode, &format!("\"{sel}\" profilinin yeni adı:"), &sel),
        DIALOG_DELETE => {
            let n = sh
                .state
                .borrow()
                .cfg
                .games
                .iter()
                .filter(|g| g.profile == sel)
                .count();
            let mut t = format!("\"{sel}\" profili silinsin mi?");
            if n > 0 {
                t.push_str(&format!(" Ona bağlı {n} oyun bağı da silinir."));
            }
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
        }
    });

    let s = sh.clone();
    g.on_pin_clicked(move || {
        if unsaved_blocks(&s) {
            return;
        }
        if let Some(sel) = selected_name(&s) {
            send_pin(&s, Some(sel));
        }
    });
    let s = sh.clone();
    g.on_unpin_clicked(move || {
        if unsaved_blocks(&s) {
            return;
        }
        send_pin(&s, None);
    });

    let s = sh.clone();
    g.on_apply_clicked(move || {
        if unsaved_blocks(&s) {
            return;
        }
        let Some(sel) = selected_name(&s) else { return };
        let name = sel.clone();
        s.request(
            PipeRequest::ApplyProfile { name: sel },
            move |sh, res| match Shell::ok_data(res) {
                Ok(_) => sh.info(format!("\"{name}\" profili uygulandı."), false),
                Err(e) => sh.info(format!("Profil uygulanamadı: {e}"), true),
            },
        );
    });

    let s = sh.clone();
    g.on_game_profile_selected(move |i, idx| {
        {
            let mut st = s.state.borrow_mut();
            let name = st
                .cfg
                .profiles
                .get(idx.max(0) as usize)
                .map(|p| p.name.clone());
            if let (Some(name), Some(game)) = (name, st.cfg.games.get_mut(i.max(0) as usize)) {
                if game.profile != name {
                    game.profile = name;
                    st.dirty = true;
                }
            }
        }
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_game_removed(move |i| {
        {
            let mut st = s.state.borrow_mut();
            if let Some(exe) = st.cfg.games.get(i.max(0) as usize).map(|g| g.exe.clone()) {
                model::unbind_game(&mut st.cfg, &exe);
                st.dirty = true;
            }
        }
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_game_browse_clicked(move || {
        if let Some(path) = filedlg::pick_exe(filedlg::active_window()) {
            if let Some(win) = s.win.upgrade() {
                win.global::<ProfilesState>().set_new_game_text(path.into());
            }
        }
    });
    let s = sh.clone();
    g.on_game_add_clicked(move |text| {
        let Some(sel) = selected_name(&s) else { return };
        let res = {
            let mut st = s.state.borrow_mut();
            let r = model::bind_game(&mut st.cfg, text.as_str(), &sel);
            if r.is_ok() {
                st.dirty = true;
            }
            r
        };
        match res {
            Ok(()) => {
                if let Some(win) = s.win.upgrade() {
                    win.global::<ProfilesState>().set_new_game_text("".into());
                }
                s.info("", false);
                s.refresh_all();
            }
            Err(e) => s.info(e, true),
        }
    });

    let s = sh.clone();
    g.on_switch_delay_changed(move |v| {
        s.state.borrow_mut().set_switch_delay(v.max(0) as u32);
        s.refresh_all();
    });
}

/// `pin` isteğini gönderir; başarıda yerel ve kaydedilmiş config'in sabit profili güncellenir
/// (hub zaten kaydetti, `dirty` değişmez).
fn send_pin(sh: &Rc<Shell>, name: Option<String>) {
    let sent = name.clone();
    sh.request(
        PipeRequest::Pin { name },
        move |sh, res| match Shell::ok_data(res) {
            Ok(_) => {
                sh.state.borrow_mut().apply_pin(sent.clone());
                sh.refresh_all();
                match sent {
                    Some(n) => sh.info(format!("\"{n}\" profili sabitlendi."), false),
                    None => sh.info("Sabitleme kaldırıldı.", false),
                }
            }
            Err(e) => sh.info(format!("Sabitlenemedi: {e}"), true),
        },
    );
}

/// Modeli yalnızca değişen satırlara dokunarak `rows` ile eşitler.
fn sync_rows<T: Clone + PartialEq + 'static>(model: ModelRc<T>, rows: Vec<T>) {
    let Some(vm) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return;
    };
    for (i, row) in rows.iter().enumerate() {
        if i >= vm.row_count() {
            vm.push(row.clone());
        } else if vm.row_data(i).as_ref() != Some(row) {
            vm.set_row_data(i, row.clone());
        }
    }
    while vm.row_count() > rows.len() {
        vm.remove(vm.row_count() - 1);
    }
}

/// Durumu arayüze yazar.
pub fn refresh(win: &AppWindow, st: &model::EditState) {
    let g = win.global::<ProfilesState>();
    let cfg = &st.cfg;
    let names = st.profile_names();
    g.set_ready(!names.is_empty());

    let shared: Vec<SharedString> = names.iter().map(|n| n.as_str().into()).collect();
    let current: Vec<SharedString> = g.get_profile_names().iter().collect();
    if current != shared {
        g.set_profile_names(ModelRc::new(VecModel::from(shared)));
    }

    let rows: Vec<ProfileRow> = cfg
        .profiles
        .iter()
        .map(|p| ProfileRow {
            name: p.name.as_str().into(),
            is_default: cfg.default_profile == p.name,
            is_pinned: cfg.pinned_profile.as_deref() == Some(p.name.as_str()),
            games: cfg.games.iter().filter(|g| g.profile == p.name).count() as i32,
        })
        .collect();
    sync_rows(g.get_profiles(), rows);

    let sel = names.iter().position(|n| *n == st.selected);
    g.set_selected_index(sel.map_or(-1, |i| i as i32));
    g.set_selected_name(st.selected.as_str().into());
    g.set_selected_is_default(sel.is_some() && cfg.default_profile == st.selected);
    g.set_selected_is_pinned(
        sel.is_some() && cfg.pinned_profile.as_deref() == Some(st.selected.as_str()),
    );
    g.set_any_pinned(
        cfg.pinned_profile
            .as_deref()
            .is_some_and(|p| cfg.profile(p).is_some()),
    );

    let games: Vec<GameRow> = cfg
        .games
        .iter()
        .map(|b| GameRow {
            exe: b.exe.as_str().into(),
            profile_index: names
                .iter()
                .position(|n| *n == b.profile)
                .map_or(-1, |i| i as i32),
        })
        .collect();
    sync_rows(g.get_games(), games);

    g.set_switch_delay(cfg.switch_delay_ms as i32);
}
