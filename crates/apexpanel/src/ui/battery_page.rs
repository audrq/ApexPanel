//! "Bildirimler" sayfasının Slint ↔ `EditState` bağlantısı: pil bildirimi ve eşikleri, DPI
//! göstergesi. Düzenlemeler yerel config'i değiştirir ve `dirty` yapar; kayıt kendiliğinden olur.

use super::{model, AppWindow, BatteryState, Shell};
use crate::config::OsdPosition;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

/// Açılır listedeki gösterge konumları (`osd-position` sırası).
const POSITIONS: [OsdPosition; 3] = [
    OsdPosition::BottomCenter,
    OsdPosition::TopCenter,
    OsdPosition::Center,
];

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<BatteryState>();
    g.set_new_threshold(20);

    let s = sh.clone();
    g.on_notify_toggled(move |on| {
        s.state.borrow_mut().set_battery_notify(on);
        s.refresh_all();
    });

    let s = sh.clone();
    g.on_threshold_added(move |v| {
        s.clear_pending_threshold();
        let pct = v.clamp(1, 100) as u8;
        // `borrow_mut` sonucu eşleşme boyunca yaşamasın: kollar `refresh_all` ile tekrar ödünç alır.
        let res = s.state.borrow_mut().add_threshold(pct);
        match res {
            Ok(()) => {
                s.info("", false);
                s.refresh_all();
            }
            Err(e) => s.info(e, true),
        }
    });
    let s = sh.clone();
    g.on_new_threshold_draft(move |text| {
        s.set_pending_threshold(text.as_str());
    });
    let s = sh.clone();
    g.on_threshold_removed(move |v| {
        s.state.borrow_mut().remove_threshold(v.clamp(1, 100) as u8);
        s.refresh_all();
    });

    let s = sh.clone();
    g.on_osd_toggled(move |on| {
        s.state.borrow_mut().set_osd_enabled(on);
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_osd_duration_changed(move |v| {
        s.clear_spin_if(&model::SpinTarget::OsdDuration);
        s.state.borrow_mut().set_osd_duration(v.max(0) as u32);
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_osd_duration_draft(move |text| {
        s.set_spin_draft(
            model::SpinTarget::OsdDuration,
            text.as_str(),
            model::OSD_DURATION_RANGE.0 as i32,
            model::OSD_DURATION_RANGE.1 as i32,
        );
    });
    let s = sh.clone();
    g.on_osd_position_selected(move |i| {
        if let Some(&position) = POSITIONS.get(i.max(0) as usize) {
            s.state.borrow_mut().set_osd_position(position);
            s.refresh_all();
        }
    });
}

/// Durumu arayüze yazar; `ready` config henüz alınmadıysa denetimleri kapatır.
pub fn refresh(win: &AppWindow, st: &model::EditState, ready: bool) {
    let g = win.global::<BatteryState>();
    let cfg = &st.cfg;
    g.set_ready(ready);
    g.set_notify(cfg.battery.notify);
    let thresholds: Vec<i32> = cfg
        .battery
        .thresholds
        .iter()
        .map(|&t| i32::from(t))
        .collect();
    g.set_thresholds(ModelRc::new(VecModel::from(thresholds)));
    g.set_can_add_threshold(cfg.battery.thresholds.len() < model::MAX_THRESHOLDS);
    g.set_osd_enabled(cfg.osd.enabled);
    g.set_osd_duration(cfg.osd.duration_ms as i32);
    g.set_osd_position(
        POSITIONS
            .iter()
            .position(|&p| p == cfg.osd.position)
            .map_or(0, |i| i as i32),
    );
}
