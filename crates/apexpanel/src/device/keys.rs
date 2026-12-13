//! Tuş matrisini (208/80) okuma ve doğrulamalı yazma. Cihazda doğrulandı (2026-12-13): 208 ve
//! 80 `[1]` yuvayı seçer (etkin yuvadan bağımsız); yazma geri okumayla görülür, SET'e ack yok.

use super::mouse::{self, ApplyOutcome, MouseError, MouseLink, MAX_SLOT, WIRED_WRITE_MSG};
use crate::config::Profile;
use apex_proto::cmd::MOUSE_GET_KEYMATRIX;
use apex_proto::keys::{
    build_set_key, code_to_hex, matrix_entries, matrix_plausible, parse_code_hex, LEFT_CLICK,
    MATRIX_LEN, USER_KEYS,
};
use std::time::Duration;

pub type Code = [u8; 4];

/// Yuvanın 16 girişini okur. Cevap komut yankısı taşımaz (geçerlilik röle hazır olmasına ve
/// `matrix_plausible`a dayanır); bayat/boş tampon hata sayılır.
pub fn read_matrix(l: &dyn MouseLink, slot: u8) -> Result<[Code; MATRIX_LEN], MouseError> {
    if slot > MAX_SLOT {
        return Err(MouseError::Failed("yuva 0..=7 olmalı".into()));
    }
    let r = mouse::get_raw(l, MOUSE_GET_KEYMATRIX, Some(slot))?;
    if !matrix_plausible(&r) {
        return Err(MouseError::Failed(
            "208 cevabı geçersiz (bayat ya da boş tampon)".into(),
        ));
    }
    Ok(matrix_entries(&r))
}

pub fn read_user_keys(l: &dyn MouseLink, slot: u8) -> Result<[Code; USER_KEYS], MouseError> {
    let m = read_matrix(l, slot)?;
    let mut out = [[0u8; 4]; USER_KEYS];
    out.copy_from_slice(&m[..USER_KEYS]);
    Ok(out)
}

/// Etkin yuvanın ilk 6 girişi (boru `read_keys` cevabı için).
pub fn read_active_user_keys(l: &dyn MouseLink) -> Result<[Code; USER_KEYS], MouseError> {
    let (_, o) = mouse::read_211(l)?;
    read_user_keys(l, o.profile)
}

/// Boru cevabı gövdesi: `{"keys": ["01 00 F0 00", …]}`.
pub fn keys_json(keys: &[Code; USER_KEYS]) -> serde_json::Value {
    let hex: Vec<String> = keys.iter().map(|c| code_to_hex(*c)).collect();
    serde_json::json!({ "keys": hex })
}

/// Profildeki hex listesini kodlara çevirir; boş liste `None` (tuşlara dokunma). `Config::sanitize`
/// geçersiz listeyi zaten boşaltır; buradaki hata onu atlayan bir yolun savunmasıdır.
pub fn profile_codes(p: &Profile) -> Result<Option<[Code; USER_KEYS]>, MouseError> {
    if p.keys.is_empty() {
        return Ok(None);
    }
    let bad = || {
        MouseError::Failed(format!(
            "Profil '{}': tuş atamaları geçersiz (6 giriş ve \"01 00 F0 00\" biçimi gerekir)",
            p.name
        ))
    };
    if p.keys.len() != USER_KEYS {
        return Err(bad());
    }
    let mut out = [[0u8; 4]; USER_KEYS];
    for (o, k) in out.iter_mut().zip(&p.keys) {
        *o = parse_code_hex(k).ok_or_else(bad)?;
    }
    Ok(Some(out))
}

/// `slot` yuvasının 0..=5 girişlerini `want` yapar: yalnızca farklı girişler 80 ile yazılır
/// (her paket bir giriş), sonra 208 yeniden okunup doğrulanır: 0..=5 istenen değerde, 6..=15
/// yazmadan öncekiyle aynı olmalı. Uyuşmazlıkta değişen girişler özgün değerlerine geri yazılır
/// (en iyi çaba) ve hata döner. Sol tık `want`ta yoksa aygıta hiç dokunulmaz.
pub fn apply_keys(
    l: &dyn MouseLink,
    slot: u8,
    want: &[Code; USER_KEYS],
    settle: Duration,
) -> Result<ApplyOutcome, MouseError> {
    if !l.writable() {
        return Err(MouseError::Failed(WIRED_WRITE_MSG.into()));
    }
    if slot > MAX_SLOT {
        return Err(MouseError::Failed("yuva 0..=7 olmalı".into()));
    }
    if !want.contains(&LEFT_CLICK) {
        return Err(MouseError::Failed(
            "Sol tık atanmamış; tuş atamaları uygulanmadı".into(),
        ));
    }
    let before = read_matrix(l, slot)?;
    let mut changed: Vec<usize> = (0..USER_KEYS).filter(|&i| before[i] != want[i]).collect();
    if changed.is_empty() {
        return Ok(ApplyOutcome::Unchanged);
    }
    // Sol tıkı kazanan giriş ilk yazılır: yazma ortasında kesilse bile matriste sol tık hiç
    // kaybolmaz (taşınırken bir an iki yerde durur).
    changed.sort_by_key(|&i| (want[i] != LEFT_CLICK, i));
    // Tüm paketler gönderimden ÖNCE kurulur.
    let packets = changed
        .iter()
        .map(|&i| build_set_key(slot, i as u8, want[i]))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| MouseError::Failed(e.to_string()))?;
    for p in &packets {
        mouse::send_set(l, p)?;
        std::thread::sleep(settle);
    }
    // Geri okuma: yeniden deneme yok; uyuşmazlık hatadır.
    let after = read_matrix(l, slot)?;
    let bad: Vec<usize> = (0..MATRIX_LEN)
        .filter(|&i| after[i] != if i < USER_KEYS { want[i] } else { before[i] })
        .collect();
    if bad.is_empty() {
        return Ok(ApplyOutcome::Written {
            packets: packets.len() as u8,
        });
    }
    let state = if after == before {
        "hiçbir giriş değişmedi".to_string()
    } else {
        for i in (0..USER_KEYS).filter(|&i| after[i] != before[i]) {
            if let Ok(p) = build_set_key(slot, i as u8, before[i]) {
                let _ = mouse::send_set(l, &p);
                std::thread::sleep(settle);
            }
        }
        match read_matrix(l, slot) {
            Ok(m) if m == before => "özgün değerler geri yazıldı".to_string(),
            _ => "özgün değerler geri yazılamadı, tuşları yedekten geri yükleyin".to_string(),
        }
    };
    Err(MouseError::Failed(format!(
        "doğrulanamadı: tuş girişleri geri okumayla uyuşmuyor (girişler {bad:?}); {state}"
    )))
}

#[cfg(test)]
mod tests {
    use super::super::mouse::fake::*;
    use super::*;

    const Z: Duration = Duration::ZERO;

    fn defaults() -> [Code; USER_KEYS] {
        let m = default_matrix();
        let mut d = [[0u8; 4]; USER_KEYS];
        d.copy_from_slice(&m[..USER_KEYS]);
        d
    }

    fn writes(m: &FakeMouse) -> Vec<(u8, u8, Code)> {
        m.0.borrow().key_writes.clone()
    }

    #[test]
    fn read_keys_returns_fake_default_matrix() {
        let m = FakeMouse::new();
        assert_eq!(read_matrix(&m, 0).unwrap(), default_matrix());
        assert_eq!(read_user_keys(&m, 1).unwrap(), defaults());
        assert!(m.sets().is_empty(), "okuma SET göndermez");
    }

    #[test]
    fn apply_keys_writes_only_changed_entries() {
        let m = FakeMouse::new();
        // Değişiklik yok: hiçbir şey yazılmaz.
        assert_eq!(
            apply_keys(&m, 0, &defaults(), Z),
            Ok(ApplyOutcome::Unchanged)
        );
        assert!(m.sets().is_empty());
        // Yalnızca 3. girişi (ileri) "geri"ye çevir: tek paket, doğru yuva/indeks/kod.
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert_eq!(
            apply_keys(&m, 1, &want, Z),
            Ok(ApplyOutcome::Written { packets: 1 })
        );
        assert_eq!(writes(&m), vec![(1, 3, [1, 0, 0xF3, 0])]);
        assert_eq!(m.sets(), vec![80]);
        // Yuva 1 değişti, yuva 0 değişmedi; 6..16 girişlerine dokunulmadı.
        assert_eq!(read_user_keys(&m, 1).unwrap(), want);
        assert_eq!(read_matrix(&m, 0).unwrap(), default_matrix());
        assert_eq!(read_matrix(&m, 1).unwrap()[6..], default_matrix()[6..]);
        // İki giriş birden: yalnızca fark edenler, artan indeksle.
        let mut want2 = want;
        want2[1] = [0, 0, 0, 0];
        want2[4] = [3, 205, 0, 0];
        assert_eq!(
            apply_keys(&m, 1, &want2, Z),
            Ok(ApplyOutcome::Written { packets: 2 })
        );
        let w = writes(&m);
        assert_eq!(w[1..], [(1, 1, [0, 0, 0, 0]), (1, 4, [3, 205, 0, 0])]);
    }

    #[test]
    fn apply_keys_verifies_by_readback() {
        // Fare yazmayı yok sayar: geri okuma uyuşmaz, hata.
        let m = FakeMouse::new();
        m.0.borrow_mut().ignore_writes = true;
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        let e = apply_keys(&m, 0, &want, Z).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("doğrulanamadı")),
            "{e:?}"
        );
        // Yazma 7. girişi de bozarsa (kenar etki) hata ve özgün değerler geri yazılır.
        let m = FakeMouse::new();
        m.0.borrow_mut().key_collateral = true;
        let e = apply_keys(&m, 0, &want, Z).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("doğrulanamadı")),
            "{e:?}"
        );
        assert_eq!(
            m.0.borrow().keys[0][3],
            [1, 0, 0xF4, 0],
            "değişen giriş özgün değerine geri yazılmalı"
        );
    }

    #[test]
    fn apply_keys_refuses_without_left_click_and_sends_nothing() {
        let m = FakeMouse::new();
        let mut want = defaults();
        want[0] = [0, 0, 0, 0];
        assert!(matches!(
            apply_keys(&m, 0, &want, Z),
            Err(MouseError::Failed(t)) if t.contains("Sol tık")
        ));
        assert_eq!(m.calls(), 0, "sol tıksız atama aygıta hiç dokunmamalı");
        // Sol tık başka girişe taşınırsa yazılabilir.
        let mut moved = defaults();
        moved[0] = [1, 0, 0xF1, 0];
        moved[1] = LEFT_CLICK;
        assert_eq!(
            apply_keys(&m, 0, &moved, Z),
            Ok(ApplyOutcome::Written { packets: 2 })
        );
        // Sol tık hiçbir anda kaybolmaz: kazanan giriş (1) önce, eski yeri (0) sonra yazılır.
        let idx: Vec<u8> = writes(&m).iter().map(|w| w.1).collect();
        assert_eq!(idx, vec![1, 0]);
    }

    #[test]
    fn apply_keys_refuses_read_only_link_and_bad_slot_and_sleep() {
        let ro = ReadOnlyFake(FakeMouse::new());
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert!(apply_keys(&ro, 0, &want, Z).is_err());
        assert!(ro.0.sets().is_empty());
        let m = FakeMouse::new();
        assert!(apply_keys(&m, MAX_SLOT + 1, &want, Z).is_err());
        assert_eq!(m.calls(), 0);
        m.set_asleep(true);
        assert_eq!(apply_keys(&m, 0, &want, Z), Err(MouseError::Asleep));
        assert!(m.sets().is_empty());
    }

    #[test]
    fn stale_or_empty_matrix_reply_is_rejected() {
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0] = [[0; 4]; 16];
        assert!(matches!(read_matrix(&m, 0), Err(MouseError::Failed(_))));
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert!(apply_keys(&m, 0, &want, Z).is_err());
        assert!(m.sets().is_empty(), "geçersiz okuma varken yazılmaz");
    }

    #[test]
    fn profile_codes_parses_and_rejects() {
        let mut p = Profile::default();
        assert_eq!(profile_codes(&p), Ok(None));
        p.keys = defaults().iter().map(|c| code_to_hex(*c)).collect();
        assert_eq!(profile_codes(&p), Ok(Some(defaults())));
        p.keys.pop();
        assert!(profile_codes(&p).is_err());
        p.keys = vec!["xx".into(); 6];
        assert!(profile_codes(&p).is_err());
    }

    #[test]
    fn read_keys_pipe_shape() {
        let m = FakeMouse::new();
        let k = read_active_user_keys(&m).unwrap();
        assert_eq!(
            keys_json(&k),
            serde_json::json!({"keys": [
                "01 00 F0 00", "01 00 F1 00", "01 00 F2 00",
                "01 00 F4 00", "01 00 F3 00", "14 00 00 00"
            ]})
        );
        // Etkin yuva 1 ise onun matrisi okunur.
        let m = FakeMouse::new();
        m.0.borrow_mut().active = 1;
        m.0.borrow_mut().keys[1][2] = [1, 0, 0xF1, 0];
        assert_eq!(read_active_user_keys(&m).unwrap()[2], [1, 0, 0xF1, 0]);
        // İstek biçimi.
        assert_eq!(
            serde_json::to_string(&crate::ipc::PipeRequest::ReadKeys).unwrap(),
            r#"{"cmd":"read_keys"}"#
        );
    }
}
