//! "Genel bakış" sayfasının Slint ↔ `EditState` / `StatusData` bağlantısı.

use super::{model, mouse_page, profiles_page, view, AppWindow, OverviewProfile, OverviewState, Shell};
use crate::ipc::StatusData;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

const MAX_PROFILES: usize = 5;

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<OverviewState>();
    g.set_stages(ModelRc::new(VecModel::<i32>::default()));
    g.set_profiles(ModelRc::new(VecModel::<OverviewProfile>::default()));

    let s = sh.clone();
    g.on_stage_clicked(move |i| {
        if i < 0 {
            return;
        }
        let active = s.active_profile.borrow().clone();
        if active.is_empty() {
            return;
        }
        let idx = i as usize;
        mouse_page::change_named(&s, &active, |p| {
            if p.dpi_stages.get(idx).copied().unwrap_or(0) != 0 {
                p.active_stage = idx as u8;
            }
        });
    });

    let s = sh.clone();
    g.on_profile_clicked(move |name| {
        profiles_page::apply_profile(&s, name.to_string());
    });

    let s = sh.clone();
    g.on_pin_toggled(move |on| {
        if on {
            let active = s.active_profile.borrow().clone();
            if active.is_empty() {
                s.refresh_all();
                return;
            }
            profiles_page::send_pin(&s, Some(active));
        } else {
            profiles_page::send_pin(&s, None);
        }
    });
}

/// Genel bakış kartlarını yapılandırma ve son bağlantı durumundan doldurur.
pub fn refresh(
    win: &AppWindow,
    st: &model::EditState,
    status: Option<&StatusData>,
    conn: &view::ConnView,
    loaded: bool,
) {
    let g = win.global::<OverviewState>();
    let names = st.profile_names();
    g.set_ready(loaded);
    g.set_subtitle(conn.overview_sub.as_str().into());

    // Pil kartı.
    match conn.battery {
        Some(pct) => {
            let text = match crate::i18n::locale() {
                crate::i18n::Locale::En | crate::i18n::Locale::ZhCn => format!("{pct}%"),
                crate::i18n::Locale::Tr => format!("%{pct}"),
            };
            g.set_battery_text(text.into());
            g.set_battery_frac(f32::from(pct.min(100)) / 100.0);
        }
        None => {
            g.set_battery_text("—".into());
            g.set_battery_frac(0.0);
        }
    }
    g.set_battery_level(view::battery_level(conn.battery));
    g.set_battery_alert_text(
        crate::i18n::battery_alert_summary(st.cfg.battery.notify, &st.cfg.battery.thresholds)
            .into(),
    );
    g.set_link_text(conn.link.as_str().into());

    // Etkin profil ve "Şu an farede" yalnız fare bağlı ve yazılabilirken geçerlidir (F15).
    let active: &str = if conn.connected {
        status.map(|s| s.active_profile.as_str()).unwrap_or("")
    } else {
        ""
    };

    // Hassasiyet kartı: etkin profilin config'teki düzeyleri, yoksa status.dpi_stages.
    let stages: &[u32] = (!active.is_empty())
        .then(|| st.cfg.profile(active))
        .flatten()
        .map(|p| p.dpi_stages.as_slice())
        .unwrap_or_else(|| status.map(|s| s.dpi_stages.as_slice()).unwrap_or(&[]));
    let stages_i32: Vec<i32> = stages.iter().map(|&d| d as i32).collect();
    super::sync_model(g.get_stages(), &stages_i32);
    let active_stage = match (conn.connected, status) {
        (true, Some(s))
            if stages
                .get(usize::from(s.active_stage))
                .copied()
                .unwrap_or(0)
                != 0 =>
        {
            i32::from(s.active_stage)
        }
        _ => -1,
    };
    g.set_active_stage(active_stage);
    let dpi_text = if active_stage >= 0 {
        format!("{} DPI", stages[active_stage as usize])
    } else {
        "—".into()
    };
    g.set_dpi_text(dpi_text.into());

    // Profil kartı: en çok 5 profil (etkin olan her zaman görünür).
    let idxs = view::overview_profiles(&names, active, MAX_PROFILES);
    let profiles: Vec<OverviewProfile> = idxs
        .into_iter()
        .map(|i| {
            let raw = &names[i];
            let shown = crate::i18n::display_profile_name(raw, &names);
            OverviewProfile {
                name: shown.into(),
                raw_name: raw.as_str().into(),
                is_default: st.cfg.default_profile == *raw,
                on_mouse: conn.connected && !active.is_empty() && active == raw.as_str(),
            }
        })
        .collect();
    super::sync_model(g.get_profiles(), &profiles);
    g.set_profile_total(names.len() as i32);
    g.set_pinned(
        conn.connected && !active.is_empty() && st.cfg.pinned_profile.as_deref() == Some(active),
    );

    // Bağlantı kartı.
    g.set_stand_line(
        if conn.stand {
            crate::i18n::pick("Connected", "已连接", "Bağlı")
        } else {
            crate::i18n::pick("Disconnected", "未连接", "Bağlı değil")
        }
        .into(),
    );
    g.set_background_line(
        if status.is_some() {
            crate::i18n::pick("Running", "运行中", "Çalışıyor")
        } else {
            crate::i18n::pick("Stopped", "未运行", "Çalışmıyor")
        }
        .into(),
    );
    g.set_original_running(status.is_some_and(|s| s.driver_conflict));
}
