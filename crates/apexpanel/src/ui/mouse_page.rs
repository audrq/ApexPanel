//! "Fare" sayfasının Slint ↔ `EditState` bağlantısı. Sonraki sayfalar (profiller, pil, tuşlar)
//! aynı kalıbı ayrı dosyalarda izler: `install` geri çağrıları bağlar, `refresh` durumu arayüze yazar.

use super::{model, view, AppWindow, MouseState, Shell, StageRow};
use crate::config::{Profile, SLEEP_MAX_S};
use crate::ipc::PipeRequest;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

/// Açılır listedeki tarama hızları (sıra, `rate-index`).
const RATES: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
const DEBOUNCE_RANGE: (u8, u8) = (2, 10);
const LIFT_LAST: u8 = 2;

/// Seçili profili `f` ile değiştirir; değişiklik varsa `dirty` işaretler. Her durumda arayüz
/// durumdan yeniden yazılır (yuvarlanan değerler kutulara geri döner).
pub(super) fn change(sh: &Shell, f: impl FnOnce(&mut Profile)) {
    let sel = sh.state.borrow().selected.clone();
    change_named(sh, &sel, f);
}

/// Adı verilen profili `f` ile değiştirir (uzun süren bir okumanın cevabı geldiğinde seçim
/// değişmiş olabilir). Profil yoksa `false`; her durumda arayüz durumdan yeniden yazılır.
pub(super) fn change_named(sh: &Shell, name: &str, f: impl FnOnce(&mut Profile)) -> bool {
    let found = {
        let mut st = sh.state.borrow_mut();
        match st.cfg.profile(name) {
            Some(cur) => {
                let mut next = cur.clone();
                f(&mut next);
                if next != *cur {
                    st.edit_profile(name, |p| *p = next);
                }
                true
            }
            None => false,
        }
    };
    sh.refresh_all();
    found
}

/// `read_mouse` cevabını (profil JSON'u) seçili profile işler; ad ve tuş atamalarına dokunmaz.
fn fill_from_mouse(p: &mut Profile, m: Profile) {
    p.dpi_stages = m.dpi_stages;
    p.active_stage = m.active_stage;
    p.report_rate_hz = m.report_rate_hz;
    p.debounce_ms = m.debounce_ms;
    p.lift_cutoff = m.lift_cutoff;
    p.angle_snap = m.angle_snap;
    p.sleep_s = m.sleep_s;
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<MouseState>();
    g.set_stages(ModelRc::new(VecModel::<StageRow>::default()));

    let s = sh.clone();
    g.on_profile_selected(move |i| s.select_profile(i));
    let s = sh.clone();
    g.on_stage_changed(move |i, v| {
        let idx = i.max(0) as usize;
        let profile = s.state.borrow().selected.clone();
        s.clear_spin_if(&model::SpinTarget::MouseStage {
            profile,
            index: idx,
        });
        change(&s, |p| model::set_stage(p, idx, v.max(0) as u32));
    });
    let s = sh.clone();
    g.on_stage_draft(move |i, text| {
        let profile = s.state.borrow().selected.clone();
        s.set_spin_draft(
            model::SpinTarget::MouseStage {
                profile,
                index: i.max(0) as usize,
            },
            text.as_str(),
            model::DPI_MIN as i32,
            model::DPI_MAX as i32,
        );
    });
    let s = sh.clone();
    g.on_stage_slid(move |i, pos| {
        let idx = i.max(0) as usize;
        let profile = s.state.borrow().selected.clone();
        s.clear_spin_if(&model::SpinTarget::MouseStage {
            profile,
            index: idx,
        });
        change(&s, |p| {
            model::set_stage(p, idx, view::slider_to_dpi(pos))
        });
    });
    let s = sh.clone();
    g.on_stage_activated(move |i| {
        let idx = i.max(0) as usize;
        change(&s, |p| {
            if p.dpi_stages.get(idx).copied().unwrap_or(0) != 0 {
                p.active_stage = idx as u8;
            }
        });
    });
    let s = sh.clone();
    g.on_stage_enabled(move |i| {
        s.commit_pending_spin();
        let idx = i.max(0) as usize;
        change(&s, |p| model::enable_stage(p, idx));
    });
    let s = sh.clone();
    g.on_stage_added(move || {
        s.commit_pending_spin();
        let mut err = None;
        change(&s, |p| err = model::add_stage(p).err());
        if let Some(e) = err {
            s.info(e, true);
        }
    });
    let s = sh.clone();
    g.on_stage_removed(move |i| {
        s.commit_pending_spin();
        let mut err = None;
        change(&s, |p| {
            err = model::remove_stage(p, i.max(0) as usize).err()
        });
        if let Some(e) = err {
            s.info(e, true);
        }
    });
    let s = sh.clone();
    g.on_rate_selected(move |i| {
        change(&s, |p| {
            if let Some(&hz) = RATES.get(i.max(0) as usize) {
                p.report_rate_hz = hz;
            }
        });
    });
    let s = sh.clone();
    g.on_debounce_changed(move |v| {
        let (lo, hi) = DEBOUNCE_RANGE;
        change(&s, |p| {
            p.debounce_ms = v.clamp(i32::from(lo), i32::from(hi)) as u8
        });
    });
    let s = sh.clone();
    g.on_lift_selected(move |i| {
        change(&s, |p| {
            p.lift_cutoff = i.clamp(0, i32::from(LIFT_LAST)) as u8
        });
    });
    let s = sh.clone();
    g.on_angle_toggled(move |on| change(&s, |p| p.angle_snap = on));
    let s = sh.clone();
    g.on_sleep_changed(move |v| {
        let profile = s.state.borrow().selected.clone();
        s.clear_spin_if(&model::SpinTarget::MouseSleep { profile });
        change(&s, |p| {
            p.sleep_s = Some(v.clamp(0, i32::from(SLEEP_MAX_S)) as u16)
        });
    });
    let s = sh.clone();
    g.on_sleep_draft(move |text| {
        let profile = s.state.borrow().selected.clone();
        s.set_spin_draft(
            model::SpinTarget::MouseSleep { profile },
            text.as_str(),
            0,
            i32::from(SLEEP_MAX_S),
        );
    });
    let s = sh.clone();
    g.on_sleep_cleared(move || {
        let profile = s.state.borrow().selected.clone();
        s.clear_spin_if(&model::SpinTarget::MouseSleep { profile });
        change(&s, |p| p.sleep_s = None);
    });

    let s = sh.clone();
    g.on_read_clicked(move || {
        let Some(win) = s.win.upgrade() else { return };
        if win.global::<MouseState>().get_reading() {
            return;
        }
        s.commit_pending_spin();
        // Okuma sürerken seçim değişebilir: sonuç yalnızca okumayı başlatan profile yazılır;
        // hiç profil yokken başlatıldıysa yeni yerel varsayılan profil oluşturulur.
        let (target, started_empty) = {
            let st = s.state.borrow();
            (st.selected.clone(), st.cfg.profiles.is_empty())
        };
        win.global::<MouseState>().set_reading(true);
        s.request(PipeRequest::ReadMouse, move |sh, res| {
            if let Some(win) = sh.win.upgrade() {
                win.global::<MouseState>().set_reading(false);
            }
            match Shell::ok_data(res).and_then(|d| {
                serde_json::from_value::<Profile>(d).map_err(|e| match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Unexpected response: {e}"),
                    crate::i18n::Locale::ZhCn => format!("响应格式异常：{e}"),
                    crate::i18n::Locale::Tr => format!("Beklenmeyen cevap: {e}"),
                })
            }) {
                Ok(m) => {
                    let ok_msg = crate::i18n::pick(
                        "Mouse settings read.",
                        "已读取鼠标设置。",
                        "Fare ayarları okundu.",
                    );
                    if started_empty {
                        if sh.state.borrow().cfg.profiles.is_empty() {
                            sh.state.borrow_mut().import_first_profile(m);
                            sh.refresh_all();
                            sh.info(ok_msg, false);
                        } else {
                            sh.info(
                                crate::i18n::pick(
                                    "Read settings discarded: profiles changed in the meantime.",
                                    "未应用读取结果：配置列表在此期间已变化。",
                                    "Okunan ayarlar uygulanmadı: bu sırada profiller değişti.",
                                ),
                                true,
                            );
                        }
                        return;
                    }
                    let on_mouse_target = sh.state.borrow().selected == target
                        && sh
                            .win
                            .upgrade()
                            .is_some_and(|w| w.global::<super::ShellState>().get_page() == 1);
                    if on_mouse_target
                        && matches!(
                            sh.pending_spin.borrow().as_ref().map(|p| &p.target),
                            Some(
                                model::SpinTarget::MouseStage { profile, .. }
                                    | model::SpinTarget::MouseSleep { profile }
                            ) if *profile == target
                        )
                    {
                        sh.reset_spin_inputs();
                    }
                    if change_named(sh, &target, |p| fill_from_mouse(p, m)) {
                        sh.info(ok_msg, false);
                    } else {
                        let gone = match crate::i18n::locale() {
                            crate::i18n::Locale::En => {
                                format!("Read settings discarded: profile \"{target}\" no longer exists.")
                            }
                            crate::i18n::Locale::ZhCn => {
                                format!("未应用读取结果：配置“{target}”已不存在。")
                            }
                            crate::i18n::Locale::Tr => {
                                format!("Okunan ayarlar uygulanmadı: \"{target}\" profili artık yok.")
                            }
                        };
                        sh.info(gone, true);
                    }
                }
                Err(e) => {
                    let err_msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not read from mouse: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法从鼠标读取：{e}"),
                        crate::i18n::Locale::Tr => format!("Fareden okunamadı: {e}"),
                    };
                    sh.info(err_msg, true);
                }
            }
        });
    });
}

/// Durumu arayüze yazar (yalnızca değişen değerler dokunulur).
pub fn refresh(win: &AppWindow, loaded: bool, names: &[String], selected: &str, p: Option<&Profile>) {
    let g = win.global::<MouseState>();
    g.set_loaded(loaded);
    g.set_ready(p.is_some());
    super::sync_profile_list(
        g.get_profile_names(),
        |m| g.set_profile_names(m),
        |i| g.set_profile_index(i),
        names,
        selected,
    );

    let default = Profile::default();
    let p = p.unwrap_or(&default);
    let stages: &[u32] = if names.is_empty() { &[] } else { &p.dpi_stages };
    let enabled_n = apex_proto::enabled_stage_count(stages);

    let stage_rows: Vec<StageRow> = stages
        .iter()
        .map(|&d| StageRow {
            dpi: if d == 0 { 800 } else { d as i32 },
            pos: view::dpi_to_slider(if d == 0 { 800 } else { d }),
            slot_enabled: d != 0,
        })
        .collect();
    super::sync_model(g.get_stages(), &stage_rows);
    g.set_active_stage(i32::from(p.active_stage));
    g.set_can_add_stage(enabled_n < crate::config::MAX_STAGES);
    g.set_can_remove_stage(enabled_n > 1);
    g.set_rate_index(
        RATES
            .iter()
            .position(|&r| r == p.report_rate_hz)
            .map_or(3, |i| i as i32),
    );
    let (lo, hi) = DEBOUNCE_RANGE;
    let db = i32::from(p.debounce_ms.clamp(lo, hi));
    g.set_debounce(db);
    g.set_debounce_f(db as f32);
    g.set_lift_index(i32::from(p.lift_cutoff.min(LIFT_LAST)));
    g.set_angle_snap(p.angle_snap);
    g.set_sleep_set(p.sleep_s.is_some());
    g.set_sleep_s(i32::from(p.sleep_s.unwrap_or(0)));
}
