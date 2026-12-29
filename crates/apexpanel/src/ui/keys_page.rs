//! "Tuşlar" sayfasının Slint ↔ `EditState` bağlantısı: 6 tuşun atamaları (makro hariç). Seçenek
//! listeleri ve kod çevirileri `keys.rs`'tedir. Düzenlemeler yerel config'i değiştirir ve `dirty`
//! yapar; kaydetme ortak alt çubuktan. Profilin `keys` alanı boşsa tuş atamalarına dokunulmaz.

use super::keys::{self, Kind, DEFAULT_MATRIX, MODIFIERS};
use super::mouse_page::{change, change_named};
use super::{AppWindow, KeyRow, KeysState, Shell};
use crate::config::Profile;
use crate::ipc::PipeRequest;
use apex_proto::keys::{is_supported, USER_KEYS};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;

fn left_click_msg() -> &'static str {
    crate::i18n::pick(
        "At least one button must stay Left Click",
        "至少需保留一个按键为“左键点击”",
        "En az bir tuş sol tık olarak kalmalı",
    )
}

thread_local! {
    /// "Klavye" türü seçilmiş ama henüz tuş yakalanmamış satırlar (kod `[0;4]` iken tür
    /// "Devre dışı" görünürdü). Yalnızca arayüz durumudur, config'e girmez.
    static PENDING: Cell<[bool; USER_KEYS]> = const { Cell::new([false; USER_KEYS]) };
    /// Bekleyen "Klavye" satırlarında seçilen değiştirici taslağı (HID kodu; 0 = yok).
    static PENDING_MOD: Cell<[u8; USER_KEYS]> = const { Cell::new([0; USER_KEYS]) };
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

fn set_pending_modifier(row: usize, modifier: u8) {
    PENDING_MOD.with(|p| {
        let mut a = p.get();
        if let Some(x) = a.get_mut(row) {
            *x = modifier;
        }
        p.set(a);
    });
}

fn clear_pending_row(row: usize) {
    set_pending(row, false);
    set_pending_modifier(row, 0);
}

fn clear_pending() {
    PENDING.with(|p| p.set([false; USER_KEYS]));
    PENDING_MOD.with(|p| p.set([0; USER_KEYS]));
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

/// Arayüzde görünen kodlar: bekleyen "Klavye" satırı boş görünür. Config'e yazılmadığından
/// seçim tamamlanmadan atılırsa (profil değişimi, pencerenin kapanması) önceki atama kalır.
fn shown(mut codes: [[u8; 4]; USER_KEYS], pending: [bool; USER_KEYS]) -> [[u8; 4]; USER_KEYS] {
    for (c, p) in codes.iter_mut().zip(pending) {
        if p {
            *c = [0; 4];
        }
    }
    codes
}

/// Bekleyen satırların taslak değiştiricisini koda işler; tuş henüz seçilmediğinden anahtar
/// alanları boş kalır.
fn shown_with_modifiers(
    codes: [[u8; 4]; USER_KEYS],
    pending: [bool; USER_KEYS],
    modifiers: [u8; USER_KEYS],
) -> [[u8; 4]; USER_KEYS] {
    let mut out = shown(codes, pending);
    for (code, (&is_pending, &modifier)) in out.iter_mut().zip(pending.iter().zip(modifiers.iter())) {
        if is_pending && modifier != 0 {
            *code = keys::key_code(modifier, 0, 0);
        }
    }
    out
}

fn shown_codes(sh: &Shell) -> Option<[[u8; 4]; USER_KEYS]> {
    let pending = PENDING.with(Cell::get);
    let modifiers = PENDING_MOD.with(Cell::get);
    current_codes(sh).map(|c| shown_with_modifiers(c, pending, modifiers))
}

/// Satırı "tuş bekliyor" durumuna alır; config'e dokunmaz. Görünen atamalarda sol tık
/// kalmayacaksa seçim reddedilir.
fn hold_row(sh: &Shell, row: usize) {
    if let Some(mut codes) = shown_codes(sh) {
        if let Some(c) = codes.get_mut(row) {
            *c = [0; 4];
            if keys::has_left_click(&codes) {
                set_pending(row, true);
                set_pending_modifier(row, 0);
            } else {
                sh.info(left_click_msg(), true);
            }
        }
    }
    sh.refresh_all();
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
    // Bekleyen satırda tuşsuz (yalnız değiştirici/boş) kod eski atamayı ezmez; taslak kalır.
    if pending(row) {
        let (modifier, key, key2) = keys::key_fields(new);
        if key == 0 && key2 == 0 {
            set_pending_modifier(row, modifier);
            sh.refresh_all();
            return false;
        }
    }
    if *slot == new {
        clear_pending_row(row);
        sh.refresh_all();
        return true;
    }
    *slot = new;
    if !keys::has_left_click(&codes) {
        sh.info(left_click_msg(), true);
        sh.refresh_all();
        return false;
    }
    clear_pending_row(row);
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
        parts.push(crate::i18n::pick(
            "This profile contains an unsupported binding (e.g. macro). Button bindings will not be applied until you change it or turn off custom bindings.",
            "此配置包含不支持的按键动作（如宏）。按当前状态保存时不会下发按键映射，请更换该项或关闭自定义按键。",
            "Bu profilde desteklenmeyen bir atama var (ör. makro). Profil bu hâliyle kaydedilirse tuş atamaları uygulanmaz; o girişi değiştirin ya da atamaları kapatın.",
        ));
    }
    if !keys::has_left_click(codes) {
        parts.push(crate::i18n::pick(
            "No button is assigned to Left Click; button bindings will not be applied.",
            "当前没有任何按键设为“左键点击”，按当前状态保存时不会下发按键映射。",
            "Hiçbir tuş sol tık değil; bu hâliyle kaydedilirse tuş atamaları uygulanmaz.",
        ));
    }
    parts.join(" ")
}

/// "Fareden oku" yanıtı için istek anındaki hedefle güncel durumu karşılaştırır.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadGuard {
    Apply,
    Missing,
    Changed,
}

fn read_guard(original: Option<&[String]>, current: Option<&[String]>) -> ReadGuard {
    match (original, current) {
        (Some(a), Some(b)) if a == b => ReadGuard::Apply,
        (_, None) => ReadGuard::Missing,
        _ => ReadGuard::Changed,
    }
}

/// Dil değiştiğinde ya da başlangıçta açılır liste seçeneklerini günceller.
pub fn refresh_static_lists(win: &AppWindow) {
    let g = win.global::<KeysState>();
    let kinds = keys::kind_labels();
    g.set_kind_items(strings(kinds));
    g.set_kind_items_other(strings(
        kinds.iter().copied().chain([keys::other_label()]),
    ));
    g.set_mouse_items(strings(keys::sub_labels(Kind::Mouse)));
    g.set_wheel_items(strings(keys::sub_labels(Kind::Wheel)));
    g.set_dpi_items(strings(keys::sub_labels(Kind::Dpi)));
    g.set_media_items(strings(keys::sub_labels(Kind::Media)));
    g.set_modifier_items(strings(keys::modifier_labels()));
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<KeysState>();
    g.set_rows(ModelRc::new(VecModel::<KeyRow>::default()));
    refresh_static_lists(win);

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
        clear_pending();
        change(&s, |p| p.keys = keys);
    });

    let s = sh.clone();
    g.on_kind_selected(move |row, idx| {
        let (Some(kind), Some(codes)) = (Kind::from_index(idx), shown_codes(&s)) else {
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
            // Tuş yakalanana dek config'deki önceki atama kalır; Klavye türü arayüzde bekler.
            hold_row(&s, row);
            return;
        }
        clear_pending_row(row);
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
        let new = shown_codes(&s)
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
        let Some(m) = m else {
            s.refresh_all();
            return;
        };
        if pending(row) {
            // Tuş henüz seçilmedi: değiştirici yalnız taslakta tutulur, eski atama ezilmez.
            set_pending_modifier(row, m);
            s.refresh_all();
            return;
        }
        let code = shown_codes(&s).and_then(|c| c.get(row).copied());
        match code {
            Some(code) => {
                let (_, k1, k2) = keys::key_fields(code);
                let new = keys::key_code(m, k1, k2);
                // Değiştirici ve tuş birlikte boşaldıysa satır "Klavye" olarak bekler.
                if new == [0; 4] {
                    hold_row(&s, row);
                } else {
                    apply_row(&s, row, new);
                }
            }
            None => s.refresh_all(),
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
        let Some(code) = shown_codes(&s).and_then(|c| c.get(row).copied()) else {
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
        match shown_codes(&s).and_then(|c| c.get(row).copied()) {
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
        // Okuma sürerken seçim ya da keys değişebilir: istek anındaki profil ve değeri sakla.
        let (target, original) = {
            let st = s.state.borrow();
            let target = st.selected.clone();
            let original = st.cfg.profile(&target).map(|p| p.keys.clone());
            (target, original)
        };
        s.request(PipeRequest::ReadKeys, move |sh, res| {
            if let Some(win) = sh.win.upgrade() {
                win.global::<KeysState>().set_reading(false);
            }
            let parsed = Shell::ok_data(res).and_then(|d| {
                let list: Vec<String> = d
                    .get("keys")
                    .and_then(|k| serde_json::from_value(k.clone()).ok())
                    .unwrap_or_default();
                keys::parse_codes(&list).ok_or_else(|| {
                    crate::i18n::pick("Unexpected response", "意外的响应格式", "Beklenmeyen cevap")
                        .to_string()
                })
            });
            let codes = match parsed {
                Ok(codes) => match keys::validate(&codes) {
                    Ok(()) => codes,
                    Err(e) => {
                        let msg = match crate::i18n::locale() {
                            crate::i18n::Locale::En => format!("Read button bindings are invalid: {e}"),
                            crate::i18n::Locale::ZhCn => format!("读取到的按键映射无效：{e}"),
                            crate::i18n::Locale::Tr => format!("Okunan tuş atamaları geçersiz: {e}"),
                        };
                        sh.info(msg, true);
                        return;
                    }
                },
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not read button bindings: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法读取按键映射：{e}"),
                        crate::i18n::Locale::Tr => format!("Tuş atamaları okunamadı: {e}"),
                    };
                    sh.info(msg, true);
                    return;
                }
            };
            let current = {
                let st = sh.state.borrow();
                st.cfg.profile(&target).map(|p| p.keys.clone())
            };
            let missing_msg = || match crate::i18n::locale() {
                crate::i18n::Locale::En => {
                    format!("Read bindings discarded: profile \"{target}\" no longer exists.")
                }
                crate::i18n::Locale::ZhCn => {
                    format!("未应用读取结果：配置“{target}”已不存在。")
                }
                crate::i18n::Locale::Tr => {
                    format!("Okunan atamalar uygulanmadı: \"{target}\" profili artık yok.")
                }
            };
            match read_guard(original.as_deref(), current.as_deref()) {
                ReadGuard::Missing => {
                    sh.info(missing_msg(), true);
                    return;
                }
                ReadGuard::Changed => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!(
                            "Read bindings discarded: buttons for profile \"{target}\" changed in the meantime."
                        ),
                        crate::i18n::Locale::ZhCn => format!(
                            "未应用读取结果：配置“{target}”的按键设置在此期间已修改。"
                        ),
                        crate::i18n::Locale::Tr => format!(
                            "Okunan atamalar uygulanmadı: \"{target}\" profilinin tuşları bu sırada değişti."
                        ),
                    };
                    sh.info(msg, true);
                    return;
                }
                ReadGuard::Apply => {}
            }
            let hex = keys::to_hex(&codes);
            if sh.state.borrow().selected == target {
                clear_pending();
            }
            if !change_named(sh, &target, |p| p.keys = hex.clone()) {
                sh.info(missing_msg(), true);
                return;
            }
            LAST_READ.with(|l| *l.borrow_mut() = Some(hex));
            let warn = warning_for(&codes);
            let ok = crate::i18n::pick(
                "Button bindings read.",
                "已读取按键映射。",
                "Tuş atamaları okundu.",
            );
            if warn.is_empty() {
                sh.info(ok, false);
            } else {
                sh.info(format!("{ok} {warn}"), true);
            }
        });
    });
}

/// Durumu arayüze yazar (yalnızca değişen satırlara dokunulur).
pub fn refresh(win: &AppWindow, loaded: bool, names: &[String], selected: &str, p: Option<&Profile>) {
    let g = win.global::<KeysState>();
    g.set_loaded(loaded);
    g.set_ready(p.is_some());
    super::sync_profile_list(
        g.get_profile_names(),
        |m| g.set_profile_names(m),
        |i| g.set_profile_index(i),
        names,
        selected,
    );

    let pending_flags = PENDING.with(Cell::get);
    let modifiers = PENDING_MOD.with(Cell::get);
    let codes = p
        .and_then(codes_of)
        .map(|c| shown_with_modifiers(c, pending_flags, modifiers));
    g.set_use_keys(codes.is_some());
    g.set_warn_text(codes.as_ref().map(warning_for).unwrap_or_default().into());

    let rows: Vec<KeyRow> = codes
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, &code)| {
            let is_pending = pending_flags.get(i).copied().unwrap_or(false);
            let kind = keys::display_kind(code, is_pending);
            let (m, k1, k2) = keys::key_fields(code);
            KeyRow {
                title: keys::row_title(i).into(),
                hint: keys::row_hint(i).into(),
                kind: kind.index(),
                sub: keys::sub_index(code),
                modifier: keys::modifier_index(m),
                other: kind == Kind::Other,
                key1: keys::hid_name(k1).into(),
                key2: keys::hid_name(k2).into(),
                describe: if kind == Kind::Keyboard && is_pending && k1 == 0 && k2 == 0 {
                    crate::i18n::pick(
                        "No key selected (previous binding kept)",
                        "尚未选择按键（保留原设置）",
                        "Tuş seçilmedi (önceki atama korunuyor)",
                    )
                    .into()
                } else {
                    keys::describe(code).into()
                },
            }
        })
        .collect();
    super::sync_model(g.get_rows(), &rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_keyboard_choice_keeps_previous_assignment() {
        let saved = DEFAULT_MATRIX;
        let mut pending = [false; USER_KEYS];
        pending[1] = true;
        // Bekleyen satır arayüzde boş görünür; config'deki kodlar değişmez.
        assert_eq!(shown(saved, pending)[1], [0; 4]);
        assert_eq!(saved, DEFAULT_MATRIX);
        // Seçim atılınca (profil değişimi, kapanış) önceki atama görünür.
        assert_eq!(shown(saved, [false; USER_KEYS]), saved);
    }

    #[test]
    fn pending_modifier_stays_draft_until_key_capture() {
        let saved = DEFAULT_MATRIX;
        let ctrl = MODIFIERS[1].1;
        let mut pending = [false; USER_KEYS];
        let mut modifiers = [0u8; USER_KEYS];
        pending[1] = true;
        modifiers[1] = ctrl;
        // Yalnız değiştirici seçimi taslakta görünür; eski atama config'de korunur.
        let rendered = shown_with_modifiers(saved, pending, modifiers);
        assert_eq!(rendered[0], saved[0]);
        assert_eq!(rendered[1], keys::key_code(ctrl, 0, 0));
        assert_eq!(keys::key_fields(rendered[1]), (ctrl, 0, 0));
        assert_eq!(saved[1], DEFAULT_MATRIX[1]);
        // Tuş yakalanınca taslak değiştiriciyle birlikte tek kod olarak uygulanır.
        let (m, _, k2) = keys::key_fields(rendered[1]);
        let captured = keys::key_code(m, 6, k2);
        assert_eq!(keys::key_fields(captured), (ctrl, 6, 0));
        let matrix = [
            saved[0],
            captured,
            saved[2],
            saved[3],
            saved[4],
            saved[5],
        ];
        assert_eq!(keys::validate(&matrix), Ok(()));
        // "Yok" seçilince taslak satır yine tuşsuz bekler.
        modifiers[1] = 0;
        assert_eq!(shown_with_modifiers(saved, pending, modifiers)[1], [0; 4]);
    }

    #[test]
    fn read_result_guard_rejects_changed_or_missing_profile() {
        let original = keys::to_hex(&DEFAULT_MATRIX);
        assert_eq!(read_guard(Some(&original), Some(&original)), ReadGuard::Apply);
        let mut changed = original.clone();
        changed[0] = "01 00 F1 00".into();
        assert_eq!(
            read_guard(Some(&original), Some(&changed)),
            ReadGuard::Changed
        );
        assert_eq!(read_guard(Some(&original), None), ReadGuard::Missing);
        assert_eq!(read_guard(None, None), ReadGuard::Missing);
        assert_eq!(read_guard(None, Some(&original)), ReadGuard::Changed);
        // Sol tıkı olmayan okuma keys::validate'ten geçmez.
        let mut invalid = DEFAULT_MATRIX;
        invalid[0] = [0; 4];
        assert!(keys::validate(&invalid).is_err());
    }
}
