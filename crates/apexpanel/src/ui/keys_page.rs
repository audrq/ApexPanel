//! "Tuşlar" sayfasının Slint ↔ `EditState` bağlantısı: 6 tuşun atamaları (makro hariç). Seçenek
//! listeleri ve kod çevirileri `keys.rs`'tedir. Düzenlemeler yerel config'i değiştirir ve `dirty`
//! yapar; kaydetme ortak alt çubuktan. Profilin `keys` alanı boşsa tuş atamalarına dokunulmaz.

use super::keys::{self, Kind, DEFAULT_MATRIX, MODIFIERS, ROW_TITLES};
use super::mouse_page::{change, change_named};
use super::{AppWindow, KeyRow, KeysState, Shell};
use crate::config::Profile;
use crate::ipc::PipeRequest;
use apex_proto::keys::{is_supported, USER_KEYS};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;

const LEFT_CLICK_MSG: &str = "En az bir tuş sol tık olarak kalmalı";

thread_local! {
    /// "Klavye" türü seçilmiş ama henüz tuş yakalanmamış satırlar (kod `[0;4]` iken tür
    /// "Devre dışı" görünürdü). Yalnızca arayüz durumudur, config'e girmez.
    static PENDING: Cell<[bool; USER_KEYS]> = const { Cell::new([false; USER_KEYS]) };
    /// Son "Fareden oku" sonucu; anahtar kapalıyken açılınca varsayılan yerine bu kullanılır.
    static LAST_READ: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

fn pending(row: usize) -> bool {
    PENDING.with(|p| p.get().get(row).copied().unwrap_or(false))
}

fn set_pending(row: usize, on: bool) {
    PENDING.with(|p| {
        let mut a = p.get();
        if let Some(x) = a.get_mut(row) {
            *x = on;
        }
        p.set(a);
    });
}

fn clear_pending() {
    PENDING.with(|p| p.set([false; USER_KEYS]));
}

/// Tuş seçilmemiş "Klavye" satırı var mı? (Kaydetmeden önce uyarılır.)
pub fn has_pending() -> bool {
    PENDING.with(|p| p.get().iter().any(|&x| x))
}

/// Profil ya da config yerine geçtiğinde (seçim değişimi, geri al, arka plandan yeni config)
/// geçici arayüz durumunu sıfırlar: bekleyen "Klavye" seçimleri ve tuş yakalama.
pub fn reset_transient(win: &AppWindow) {
    clear_pending();
    win.global::<KeysState>().set_capture_row(-1);
}

/// Profilin 6 kodu (bozuk girişler devre dışı sayılır); `keys` boşsa `None` (anahtar kapalı).
fn codes_of(p: &Profile) -> Option<[[u8; 4]; USER_KEYS]> {
    if p.keys.is_empty() {
        return None;
    }
    let mut out = [[0u8; 4]; USER_KEYS];
    for (o, k) in out.iter_mut().zip(&p.keys) {
        *o = apex_proto::keys::parse_code_hex(k).unwrap_or([0; 4]);
    }
    Some(out)
}

fn current_codes(sh: &Shell) -> Option<[[u8; 4]; USER_KEYS]> {
    sh.state.borrow().profile().and_then(codes_of)
}

/// Satırın etkin türü (bekleyen "Klavye" seçimi dahil).
fn effective_kind(row: usize, code: [u8; 4]) -> Kind {
    keys::display_kind(code, pending(row))
}

/// Satırın kodunu değiştirir. Sol tık hiçbir girişte kalmayacaksa değişiklik uygulanmaz ve bilgi
/// çubuğunda gösterilir; her durumda arayüz durumdan yeniden yazılır. Uygulandıysa `true`.
fn apply_row(sh: &Shell, row: usize, new: [u8; 4]) -> bool {
    let Some(mut codes) = current_codes(sh) else {
        return false;
    };
    let Some(slot) = codes.get_mut(row) else {
        return false;
    };
    if *slot == new {
        sh.refresh_all();
        return true;
    }
    *slot = new;
    if !keys::has_left_click(&codes) {
        sh.info(LEFT_CLICK_MSG, true);
        sh.refresh_all();
        return false;
    }
    change(sh, |p| p.keys = keys::to_hex(&codes));
    true
}

/// Etkin klavye düzeni Türkçe mi (HKL'nin dil kimliği 0x041F)?
fn turkish_layout() -> bool {
    // SAFETY: parametresi yalnızca iş parçacığı kimliği (0 = çağıran); yan etkisi yok.
    let hkl = unsafe { GetKeyboardLayout(0) } as usize;
    hkl & 0xFFFF == 0x041F
}

fn strings(items: impl IntoIterator<Item = impl AsRef<str>>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(|s| SharedString::from(s.as_ref()))
            .collect::<Vec<_>>(),
    ))
}

/// Desteklenmeyen giriş ya da sol tık eksikliği için uyarı metni ("" = sorun yok).
fn warning_for(codes: &[[u8; 4]; USER_KEYS]) -> String {
    let mut parts = Vec::new();
    if codes.iter().any(|c| !is_supported(*c)) {
        parts.push(
            "Bu profilde desteklenmeyen bir atama var (ör. makro). Profil bu hâliyle kaydedilirse \
             tuş atamaları uygulanmaz; o girişi değiştirin ya da atamaları kapatın.",
        );
    }
    if !keys::has_left_click(codes) {
        parts.push("Hiçbir tuş sol tık değil; bu hâliyle kaydedilirse tuş atamaları uygulanmaz.");
    }
    parts.join(" ")
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<KeysState>();
    g.set_rows(ModelRc::new(VecModel::<KeyRow>::default()));
    g.set_kind_items(strings(keys::KIND_LABELS));
    g.set_kind_items_other(strings(
        keys::KIND_LABELS.iter().copied().chain([keys::OTHER_LABEL]),
    ));
    g.set_mouse_items(strings(keys::sub_labels(Kind::Mouse)));
    g.set_wheel_items(strings(keys::sub_labels(Kind::Wheel)));
    g.set_dpi_items(strings(keys::sub_labels(Kind::Dpi)));
    g.set_media_items(strings(keys::sub_labels(Kind::Media)));
    g.set_modifier_items(strings(keys::modifier_labels()));

    let s = sh.clone();
    g.on_profile_selected(move |i| s.select_profile(i));

    let s = sh.clone();
    g.on_use_toggled(move |on| {
        clear_pending();
        let keys = if on {
            LAST_READ
                .with(|l| l.borrow().clone())
                .filter(|k| keys::parse_codes(k).is_some_and(|c| keys::validate(&c).is_ok()))
                .unwrap_or_else(|| keys::to_hex(&DEFAULT_MATRIX))
        } else {
            Vec::new()
        };
        change(&s, |p| p.keys = keys);
    });

    let s = sh.clone();
    g.on_kind_selected(move |row, idx| {
        let (Some(kind), Some(codes)) = (Kind::from_index(idx), current_codes(&s)) else {
            s.refresh_all();
            return;
        };
        let row = row.max(0) as usize;
        let Some(&code) = codes.get(row) else {
            return;
        };
        let current = effective_kind(row, code);
        if kind == current || kind == Kind::Other {
            // "Diğer" seçilemez; liste eski değerine döner.
            s.refresh_all();
            return;
        }
        if kind == Kind::Keyboard {
            // Tuş yakalanana dek kod "devre dışı"dır; Klavye türü arayüzde bekler.
            if apply_row(&s, row, [0; 4]) {
                set_pending(row, true);
                s.refresh_all();
            }
            return;
        }
        set_pending(row, false);
        match keys::code_for(kind, 0) {
            Some(new) => {
                apply_row(&s, row, new);
            }
            None => s.refresh_all(),
        }
    });

    let s = sh.clone();
    g.on_sub_selected(move |row, sub| {
        let row = row.max(0) as usize;
        let new = current_codes(&s)
            .and_then(|c| c.get(row).copied())
            .and_then(|code| keys::code_for(keys::kind_of(code), sub));
        match new {
            Some(new) => {
                apply_row(&s, row, new);
            }
            None => s.refresh_all(),
        }
    });

    let s = sh.clone();
    g.on_modifier_selected(move |row, idx| {
        let row = row.max(0) as usize;
        let m = MODIFIERS.get(idx.max(0) as usize).map(|(_, m)| *m);
        let code = current_codes(&s).and_then(|c| c.get(row).copied());
        match (m, code) {
            (Some(m), Some(code)) => {
                let (_, k1, k2) = keys::key_fields(code);
                let new = keys::key_code(m, k1, k2);
                if apply_row(&s, row, new) {
                    // Değiştirici ve tuş birlikte boşaldıysa satır "Klavye" kalır (devre dışı değil).
                    set_pending(row, new == [0; 4]);
                    s.refresh_all();
                }
            }
            _ => s.refresh_all(),
        }
    });

    let s = sh.clone();
    g.on_capture_started(move |row, slot| {
        if let Some(win) = s.win.upgrade() {
            let g = win.global::<KeysState>();
            g.set_capture_row(row);
            g.set_capture_slot(slot);
        }
    });
    let s = sh.clone();
    g.on_capture_cancelled(move || {
        if let Some(win) = s.win.upgrade() {
            win.global::<KeysState>().set_capture_row(-1);
        }
    });
    let s = sh.clone();
    g.on_key_captured(move |row, slot, text| {
        // Tek başına değiştirici tuş ya da tanınmayan karakter: yakalama sürer.
        let Some(hid) = keys::hid_from_slint_for_layout(text.as_str(), turkish_layout()) else {
            return;
        };
        if let Some(win) = s.win.upgrade() {
            win.global::<KeysState>().set_capture_row(-1);
        }
        let row = row.max(0) as usize;
        let Some(code) = current_codes(&s).and_then(|c| c.get(row).copied()) else {
            return;
        };
        let (m, k1, k2) = keys::key_fields(code);
        let new = if slot == 0 {
            keys::key_code(m, hid, k2)
        } else if k1 != 0 {
            keys::key_code(m, k1, hid)
        } else {
            return;
        };
        apply_row(&s, row, new);
    });
    let s = sh.clone();
    g.on_second_cleared(move |row| {
        let row = row.max(0) as usize;
        match current_codes(&s).and_then(|c| c.get(row).copied()) {
            Some(code) => {
                let (m, k1, _) = keys::key_fields(code);
                apply_row(&s, row, keys::key_code(m, k1, 0));
            }
            None => s.refresh_all(),
        }
    });

    let s = sh.clone();
    g.on_read_clicked(move || {
        let Some(win) = s.win.upgrade() else { return };
        win.global::<KeysState>().set_reading(true);
        // Okuma sürerken seçim değişebilir: sonuç yalnızca okumayı başlatan profile yazılır.
        let target = s.state.borrow().selected.clone();
        s.request(PipeRequest::ReadKeys, move |sh, res| {
            if let Some(win) = sh.win.upgrade() {
                win.global::<KeysState>().set_reading(false);
            }
            let parsed = Shell::ok_data(res).and_then(|d| {
                let list: Vec<String> = d
                    .get("keys")
                    .and_then(|k| serde_json::from_value(k.clone()).ok())
                    .unwrap_or_default();
                keys::parse_codes(&list).ok_or_else(|| "Beklenmeyen cevap".to_string())
            });
            match parsed {
                Ok(codes) => {
                    let hex = keys::to_hex(&codes);
                    LAST_READ.with(|l| *l.borrow_mut() = Some(hex.clone()));
                    clear_pending();
                    if !change_named(sh, &target, |p| p.keys = hex) {
                        sh.info(
                            format!("Okunan atamalar uygulanmadı: \"{target}\" profili artık yok."),
                            true,
                        );
                        return;
                    }
                    let warn = warning_for(&codes);
                    if warn.is_empty() {
                        sh.info(
                            "Tuş atamaları okundu; kaydetmek için \"Kaydet ve uygula\".",
                            false,
                        );
                    } else {
                        sh.info(format!("Tuş atamaları okundu. {warn}"), true);
                    }
                }
                Err(e) => sh.info(format!("Tuş atamaları okunamadı: {e}"), true),
            }
        });
    });
}

/// Durumu arayüze yazar (yalnızca değişen satırlara dokunulur).
pub fn refresh(win: &AppWindow, names: &[String], selected: &str, p: Option<&Profile>) {
    let g = win.global::<KeysState>();
    g.set_ready(p.is_some());

    let shared: Vec<SharedString> = names.iter().map(|n| n.as_str().into()).collect();
    let current: Vec<SharedString> = g.get_profile_names().iter().collect();
    if current != shared {
        g.set_profile_names(ModelRc::new(VecModel::from(shared)));
    }
    g.set_profile_index(
        names
            .iter()
            .position(|n| n == selected)
            .map_or(-1, |i| i as i32),
    );

    let codes = p.and_then(codes_of);
    g.set_use_keys(codes.is_some());
    g.set_warn_text(codes.as_ref().map(warning_for).unwrap_or_default().into());

    let rows: Vec<KeyRow> = codes
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, &code)| {
            let kind = keys::display_kind(code, pending(i));
            if !keys::pending_stays(code) {
                set_pending(i, false);
            }
            let (m, k1, k2) = keys::key_fields(code);
            KeyRow {
                title: ROW_TITLES[i].into(),
                kind: kind.index(),
                sub: keys::sub_index(code),
                modifier: keys::modifier_index(m),
                other: kind == Kind::Other,
                key1: keys::hid_name(k1).into(),
                key2: keys::hid_name(k2).into(),
                describe: if kind == Kind::Keyboard && code == [0; 4] {
                    "Tuş seçilmedi".into()
                } else {
                    keys::describe(code).into()
                },
            }
        })
        .collect();

    let model = g.get_rows();
    if let Some(vm) = model.as_any().downcast_ref::<VecModel<KeyRow>>() {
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
}
