//! İlk yazmadan önce fare ayarlarının yedeği ve yedekten geri yükleme.
//!
//! Yedek `%APPDATA%\ApexPanel\backup-YYYYMMDD-HHMMSS.json` dosyasıdır:
//! `{"tarih", "kaynak": "apexpanel", "fare": {"211": "hex", "212_p0": .., "212_p1": .., "208": ..,
//! "209": .., "128": .., "143": ..}}`. Hex, apexprobe ile aynı biçimdedir (boşlukla ayrılmış,
//! büyük harf). 208/209 komut yankısı olmadan cevap verir; ham cevap yedeğe olduğu gibi girer.

use super::mouse::{self, MouseError, MouseLink, Want, SETTLE};
use crate::config;
use apex_proto::cmd::{
    GET_INFOR, GET_REV, MOUSE_GET_FNMATRIX, MOUSE_GET_KEYMATRIX, MOUSE_GET_OPTIONPARAM0,
};
use apex_proto::{decode_dpi, decode_options0, DpiStages, MouseOptions};
use std::path::{Path, PathBuf};

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_hex(s: &str) -> Option<[u8; 64]> {
    let mut out = [0u8; 64];
    let mut n = 0;
    for tok in s.split_whitespace() {
        *out.get_mut(n)? = u8::from_str_radix(tok, 16).ok()?;
        n += 1;
    }
    (n == 64).then_some(out)
}

/// Yerel saat: (dosya adı damgası `YYYYMMDD-HHMMSS`, okunur `YYYY-MM-DD HH:MM:SS`).
fn local_stamp() -> (String, String) {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME düz veri; sıfır geçerli başlangıçtır ve GetLocalTime onu doldurur.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    (
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        ),
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        ),
    )
}

fn is_usable_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Config'te yedek yolu var ve dosya mevcutsa `None`; yoksa fareyi okuyup yedeği
/// `%APPDATA%\ApexPanel` altına yazar ve yolunu döndürür (çağıran config'e kaydettirir).
#[allow(dead_code)] // brif arayüzü; işçi test edilebilirlik için `ensure_in` kullanır
pub fn ensure(
    l: &dyn MouseLink,
    cfg_backup: &Option<String>,
) -> Result<Option<PathBuf>, MouseError> {
    ensure_in(l, cfg_backup, &config::app_dir())
}

pub fn ensure_in(
    l: &dyn MouseLink,
    cfg_backup: &Option<String>,
    dir: &Path,
) -> Result<Option<PathBuf>, MouseError> {
    if cfg_backup
        .as_deref()
        .is_some_and(|p| is_usable_file(Path::new(p)))
    {
        return Ok(None);
    }
    let mut fare = serde_json::Map::new();
    let mut put = |k: &str, v: String| {
        fare.insert(k.to_string(), serde_json::Value::String(v));
    };

    // Zorunlu okumalar: geçersizse yedek (ve dolayısıyla yazma) yapılmaz.
    let r211 = mouse::get_raw(l, MOUSE_GET_OPTIONPARAM0, None)?;
    let o = decode_options0(&r211)
        .map_err(|e| MouseError::Failed(format!("211 cevabı geçersiz, yedek alınamadı: {e}")))?;
    put("211", hex(&r211));
    // Yuva 0 ve 1 her zaman; etkin yuva başkaysa onun 212'si de (geri yükleme için).
    let mut slots = vec![0u8, 1];
    if o.profile > 1 {
        slots.push(o.profile);
    }
    for slot in slots {
        let (r, _) = mouse::read_212(l, slot).map_err(|e| match e {
            MouseError::Failed(m) => {
                MouseError::Failed(format!("212 (yuva {slot}), yedek alınamadı: {m}"))
            }
            other => other,
        })?;
        put(&format!("212_p{slot}"), hex(&r));
    }
    // İsteğe bağlı okumalar: cihaz G/Ç'si koparsa ya da fare uyursa yedek tamamlanmaz; yalnızca
    // geçersiz cevap yedekte "HATA" olarak kalır. Yalnızca 208/209 yankısız cevap verir (ham
    // cevap olduğu gibi yazılır); 128/143'te yankısız cevap bayat/yanlış sayılır.
    for cmd in [MOUSE_GET_KEYMATRIX, MOUSE_GET_FNMATRIX] {
        put(&cmd.to_string(), hex(&mouse::get_raw(l, cmd, None)?));
    }
    for cmd in [GET_REV, GET_INFOR] {
        match mouse::get_checked(l, cmd) {
            Ok(r) => put(&cmd.to_string(), hex(&r)),
            Err(MouseError::Failed(m)) => put(&cmd.to_string(), format!("HATA: {m}")),
            Err(e) => return Err(e),
        }
    }

    let (name_stamp, human) = local_stamp();
    let doc = serde_json::json!({
        "tarih": human,
        "kaynak": "apexpanel",
        "fare": fare,
    });
    let text = serde_json::to_string_pretty(&doc)
        .map_err(|e| MouseError::Failed(format!("yedek yazılamadı: {e}")))?;
    let io = |e: std::io::Error| MouseError::Failed(format!("yedek yazılamadı: {e}"));
    std::fs::create_dir_all(dir).map_err(io)?;
    let path = dir.join(format!("backup-{name_stamp}.json"));
    // Aynı saniyede yazılmış yedek aynı durumu taşır; üstüne yazılmaz.
    if !is_usable_file(&path) {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(io)?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(e)
        })?;
    }
    Ok(Some(path))
}

/// Yedek dosyasından çözülmüş değerler.
struct Backup {
    opts0: MouseOptions,
    /// (yuva, 212 kaydı): 0, 1 ve (etkin yuva > 1 ise) etkin yuva; hepsi zorunludur.
    dpi: Vec<(u8, DpiStages)>,
}

fn load(path: &Path) -> Result<Backup, MouseError> {
    let bad = |m: String| MouseError::Failed(format!("Yedek okunamadı: {m}"));
    let text = std::fs::read_to_string(path).map_err(|e| bad(e.to_string()))?;
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let fare = doc
        .get("fare")
        .ok_or_else(|| bad("\"fare\" bölümü yok".into()))?;
    let get = |k: &str| -> Option<[u8; 64]> { parse_hex(fare.get(k)?.as_str()?) };
    let opts0 = get("211")
        .and_then(|r| decode_options0(&r).ok())
        .ok_or_else(|| bad("211 kaydı eksik ya da geçersiz".into()))?;
    let a = opts0.profile;
    let mut slots = vec![0u8, 1];
    if a > 1 {
        slots.push(a);
    }
    let mut dpi = Vec::new();
    for s in slots {
        let key = format!("212_p{s}");
        let d = get(&key)
            .filter(|r| r[1] == s)
            .and_then(|r| decode_dpi(&r).ok())
            .ok_or_else(|| bad(format!("{key} kaydı eksik, bozuk ya da yanlış yuvadan")))?;
        dpi.push((s, d));
    }
    Ok(Backup { opts0, dpi })
}

/// Yedekteki ayarları fareye geri yükler. 211 yalnızca yedek anındaki etkin yuvayı kapsar: o
/// yuva tam geri yüklenir, öteki yuvaların (0 ve 1) yalnızca DPI kademeleri. Etkin yuva sonda
/// yeniden seçilir. Hiçbir SET gönderilmeden önce tüm yuvaların hedefleri doğrulanır.
pub fn restore_from(l: &dyn MouseLink, path: &Path) -> Result<(), MouseError> {
    restore_with(l, path, SETTLE)
}

fn restore_with(
    l: &dyn MouseLink,
    path: &Path,
    settle: std::time::Duration,
) -> Result<(), MouseError> {
    let b = load(path)?;
    let a = b.opts0.profile;
    let mut plan: Vec<(u8, Want)> = b
        .dpi
        .iter()
        .filter(|(s, _)| *s != a)
        .map(|(s, d)| {
            (
                *s,
                Want {
                    stages: Some(d.stages.clone()),
                    active_stage: Some(d.active),
                    ..Want::default()
                },
            )
        })
        .collect();
    let own = b
        .dpi
        .iter()
        .find(|(s, _)| *s == a)
        .map(|(_, d)| d)
        .ok_or_else(|| MouseError::Failed("Yedekte etkin yuvanın DPI kaydı yok".into()))?;
    let o = &b.opts0;
    plan.push((
        a,
        Want {
            rate_hz: Some(o.report_rate_hz),
            debounce_ms: Some(o.debounce_ms),
            lift_cutoff: Some(o.lift_cutoff),
            angle_snap: Some(o.angle_snap),
            x_sensitivity: Some(o.x_sensitivity),
            y_sensitivity: Some(o.y_sensitivity),
            stages: Some(own.stages.clone()),
            active_stage: Some(own.active),
        },
    ));
    // Yarım yazma olmasın: önce hepsi doğrulanır.
    for (_, w) in &plan {
        w.validate()?;
    }
    for (slot, w) in &plan {
        mouse::apply_want(l, *slot, w, settle)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::mouse::fake::*;
    use super::*;
    use std::time::Duration;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p =
                std::env::temp_dir().join(format!("apexpanel-bkp-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ensure_skips_when_file_exists() {
        let t = Tmp::new("skip");
        let existing = t.0.join("backup-20260101-000000.json");
        std::fs::write(&existing, "{}").unwrap();
        let m = FakeMouse::new();
        let r = ensure_in(&m, &Some(existing.to_string_lossy().into_owned()), &t.0);
        assert_eq!(r, Ok(None));
        assert_eq!(m.calls(), 0, "yedek varken fareye dokunulmamalı");
    }

    #[test]
    fn ensure_writes_json_with_hex() {
        let t = Tmp::new("write");
        let m = FakeMouse::new();
        // Yol config'te var ama dosya yok: yeni yedek alınır.
        let missing = Some(t.0.join("yok.json").to_string_lossy().into_owned());
        let path = ensure_in(&m, &missing, &t.0).unwrap().unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("backup-") && name.ends_with(".json"),
            "{name}"
        );
        assert_eq!(name.len(), "backup-YYYYMMDD-HHMMSS.json".len());
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["kaynak"], "apexpanel");
        assert!(doc["tarih"].as_str().unwrap().starts_with("20"));
        for k in ["211", "212_p0", "212_p1", "208", "209", "128", "143"] {
            assert!(doc["fare"][k].is_string(), "{k}");
        }
        // 211 hex'i tam 64 bayt ve D3 ile başlar; 208 yankısız ham cevap (01 .. F0).
        assert!(parse_hex(doc["fare"]["211"].as_str().unwrap()).unwrap()[0] == 0xD3);
        assert!(doc["fare"]["208"].as_str().unwrap().starts_with("01 00 F0"));
        assert!(m.sets().is_empty(), "yedek yalnızca okur");
        // İkinci çağrı (yol kaydedilmiş): atlanır.
        let again = ensure_in(&m, &Some(path.to_string_lossy().into_owned()), &t.0);
        assert_eq!(again, Ok(None));
    }

    #[test]
    fn ensure_fails_without_writing_when_mouse_asleep_or_dir_unwritable() {
        let t = Tmp::new("fail");
        let m = FakeMouse::new();
        m.set_asleep(true);
        assert_eq!(ensure_in(&m, &None, &t.0), Err(MouseError::Asleep));
        assert!(std::fs::read_dir(&t.0).unwrap().next().is_none());
        // Klasör yolu bir dosya: oluşturulamaz.
        let file = t.0.join("dosya");
        std::fs::write(&file, "x").unwrap();
        let m = FakeMouse::new();
        let e = ensure_in(&m, &None, &file.join("alt")).unwrap_err();
        assert!(matches!(e, MouseError::Failed(_)), "{e}");
    }

    #[test]
    fn restore_applies_backup_values_to_both_slots() {
        let t = Tmp::new("restore");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Fareyi bozalım: yuva 1 etkin, her iki yuvanın ayarları farklı.
        {
            let mut s = m.0.borrow_mut();
            s.active = 1;
            s.o0[1] = reply_211(8000, 9, 3, true);
            s.o1[1] = reply_212(&[400, 500, 600], 2);
            s.o1[0] = reply_212(&[100], 0);
        }
        // Yedek yuva 0 etkinken alındı: yuva 0 tam, yuva 1 yalnızca DPI geri gelir.
        restore_with(&m, &path, Duration::ZERO).unwrap();
        let s = m.0.borrow();
        assert_eq!(s.active, 0);
        drop(s);
        let (p0, _, _) = mouse::read_profile(&m).unwrap();
        assert_eq!(p0.dpi_stages, vec![800, 1600, 3200]);
        assert_eq!((p0.report_rate_hz, p0.debounce_ms), (1000, 4));
        let (_, d1) = mouse::read_212(&m, 1).unwrap();
        assert_eq!(d1.stages, vec![1200, 2400]);
        // Yuva 1'in 211 ayarlarına (8000 Hz) dokunulmadı.
        assert_eq!(m.0.borrow().o0[1][9], apex_proto::rate_code(8000).unwrap());
    }

    #[test]
    fn ensure_backs_up_active_slot_above_one_and_restore_handles_it() {
        let t = Tmp::new("slot3");
        let m = FakeMouse::new();
        {
            let mut s = m.0.borrow_mut();
            s.active = 3;
            s.o0[3] = reply_211(2000, 6, 2, true);
            s.o1[3] = reply_212(&[700, 900], 1);
        }
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(doc["fare"]["212_p3"].is_string());
        {
            let mut s = m.0.borrow_mut();
            s.o0[3] = reply_211(500, 4, 1, false);
            s.o1[3] = reply_212(&[100], 0);
        }
        restore_with(&m, &path, Duration::ZERO).unwrap();
        assert_eq!(m.0.borrow().active, 3);
        let (p, _, _) = mouse::read_profile(&m).unwrap();
        assert_eq!(
            (
                p.report_rate_hz,
                p.debounce_ms,
                p.dpi_stages,
                p.active_stage
            ),
            (2000, 6, vec![700, 900], 1)
        );
    }

    #[test]
    fn restore_with_missing_or_bad_record_sends_no_set() {
        let t = Tmp::new("badrec");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        // 212_p1 kaydı eksik.
        doc["fare"].as_object_mut().unwrap().remove("212_p1");
        let bad = t.0.join("bad.json");
        std::fs::write(&bad, doc.to_string()).unwrap();
        let before = m.calls();
        let e = restore_with(&m, &bad, Duration::ZERO).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(s) if s.contains("212_p1")),
            "{e}"
        );
        // 212_p0 kaydı yanlış yuvadan ([1] = 1).
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut raw = parse_hex(doc["fare"]["212_p0"].as_str().unwrap()).unwrap();
        raw[1] = 1;
        doc["fare"]["212_p0"] = serde_json::Value::String(hex(&raw));
        std::fs::write(&bad, doc.to_string()).unwrap();
        assert!(restore_with(&m, &bad, Duration::ZERO).is_err());
        assert_eq!(m.calls(), before, "geçersiz yedekte aygıta hiç dokunulmadı");
    }

    #[test]
    fn invalid_get_rev_or_infor_reply_is_recorded_as_error() {
        let t = Tmp::new("badinfo");
        let m = FakeMouse::new();
        m.0.borrow_mut().bad_info = true;
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(doc["fare"]["128"].as_str().unwrap().starts_with("HATA"));
        assert!(doc["fare"]["143"].as_str().unwrap().starts_with("HATA"));
        assert!(doc["fare"]["208"].as_str().unwrap().starts_with("01 00 F0"));
    }
}
