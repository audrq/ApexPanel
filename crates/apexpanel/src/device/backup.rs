//! İlk yazmadan önce fare ayarlarının yedeği ve yedekten geri yükleme.
//!
//! Yedek `%APPDATA%\ApexPanel\backup-YYYYMMDD-HHMMSS.json` dosyasıdır:
//! `{"tarih", "kaynak": "apexpanel", "fare": {"211": "hex", "212_p0": .., "212_p1": .., "208": ..,
//! "209": .., "128": .., "143": ..}}`; yuva 1'in (ya da etkin olmayan yuvanın) 211'i yuvaya ilk
//! geçişte `211_p<yuva>` olarak eklenir. Hex, apexprobe ile aynı biçimdedir (boşlukla ayrılmış,
//! büyük harf). 208/209 komut yankısı olmadan cevap verir; ham cevap yedeğe olduğu gibi girer.

use super::keys::{self, Code};
use super::mouse::{self, MouseError, MouseLink, Want, MAX_SLOT, SETTLE};
use apex_proto::cmd::{
    GET_INFOR, GET_REV, MOUSE_GET_FNMATRIX, MOUSE_GET_KEYMATRIX, MOUSE_GET_OPTIONPARAM0,
};
use apex_proto::keys::{matrix_entries, matrix_plausible, LEFT_CLICK, MATRIX_LEN, USER_KEYS};
use apex_proto::{decode_dpi, decode_options0, DpiStages, MouseOptions};
use std::path::{Path, PathBuf};

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `208`/`208_p<N>` kaydı: `apexprobe backup` bu kayıtları `YANKISIZ:` önekiyle yazar (cevap komut
/// yankısı taşımaz); önek soyulur. Öteki kayıtlar (yankılı 211/212...) sıkı `parse_hex` ile okunur.
fn parse_keys_hex(s: &str) -> Option<[u8; 64]> {
    let s = s.trim();
    parse_hex(s.strip_prefix("YANKISIZ:").unwrap_or(s))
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

fn is_backup_name(name: &str) -> bool {
    name.starts_with("backup-") && name.ends_with(".json")
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Yedek sayılabilir mi: `dir` altında `backup-*.json`, apexpanel yedeği (`kaynak`), 211 ve
/// gerekli 212 kayıtları çözülüyor.
fn valid_backup(p: &Path, dir: &Path) -> bool {
    p.parent().is_some_and(|d| same_dir(d, dir))
        && p.file_name()
            .is_some_and(|n| is_backup_name(&n.to_string_lossy()))
        && is_usable_file(p)
        && load(p).is_ok()
}

/// Klasördeki en eski geçerli yedek (adlar zaman damgalı olduğundan sözlük sırası = zaman).
fn oldest_valid(dir: &Path) -> Option<PathBuf> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| is_backup_name(&n.to_string_lossy()))
        })
        .collect();
    names.sort();
    names.into_iter().find(|p| valid_backup(p, dir))
}

/// Config'teki yol geçerli bir apexpanel yedeğiyse `None`. Değilse: klasörde zaten geçerli bir
/// yedek varsa en eskisi döner (yeni yedek, değişmiş fareyi "özgün" diye saklamasın; çağıran
/// config'e kaydettirir); hiç yedek yoksa fareyi okuyup yeni yedeği `%APPDATA%\ApexPanel`
/// altına yazar ve yolunu döndürür.
pub fn ensure_in(
    l: &dyn MouseLink,
    cfg_backup: &Option<String>,
    dir: &Path,
) -> Result<Option<PathBuf>, MouseError> {
    if cfg_backup
        .as_deref()
        .is_some_and(|p| valid_backup(Path::new(p), dir))
    {
        return Ok(None);
    }
    if let Some(old) = oldest_valid(dir) {
        return Ok(Some(old));
    }
    let mut fare = serde_json::Map::new();
    let mut put = |k: &str, v: String| {
        fare.insert(k.to_string(), serde_json::Value::String(v));
    };

    // Zorunlu okumalar: geçersizse yedek (ve dolayısıyla yazma) yapılmaz.
    let r211 = mouse::get_raw(l, MOUSE_GET_OPTIONPARAM0, None)?;
    let o = decode_options0(&r211).map_err(|e| {
        MouseError::Failed(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("invalid 211 reply; could not create backup: {e}"),
            crate::i18n::Locale::ZhCn => format!("211 响应无效，无法创建备份：{e}"),
            crate::i18n::Locale::Tr => format!("211 cevabı geçersiz, yedek alınamadı: {e}"),
        })
    })?;
    put("211", hex(&r211));
    // Yuva 0 ve 1 her zaman; etkin yuva başkaysa onun 212'si de (geri yükleme için).
    let mut slots = vec![0u8, 1];
    if o.profile > 1 {
        slots.push(o.profile);
    }
    for slot in slots {
        let (r, _) = mouse::read_212(l, slot).map_err(|e| match e {
            MouseError::Failed(m) => MouseError::Failed(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("212 (slot {slot}); could not create backup: {m}"),
                crate::i18n::Locale::ZhCn => format!("212（槽位 {slot}）读取失败，无法创建备份：{m}"),
                crate::i18n::Locale::Tr => format!("212 (yuva {slot}), yedek alınamadı: {m}"),
            }),
            other => other,
        })?;
        put(&format!("212_p{slot}"), hex(&r));
    }
    // İsteğe bağlı okumalar: cihaz G/Ç'si koparsa ya da fare uyursa yedek tamamlanmaz; yalnızca
    // geçersiz cevap yedekte "HATA" olarak kalır. Yalnızca 208/209 yankısız cevap verir (ham
    // cevap olduğu gibi yazılır); 128/143'te yankısız cevap bayat/yanlış sayılır.
    // 208 yuva başınadır (`[1]` yuvayı seçer; cihazda doğrulandı): yuva 0 `208`, yuva 1 `208_p1`.
    // Bayat/boş tampon ya da sol tıksız matris özgün sayılmaz: bir kez yeniden okunur, yine
    // geçersizse kayıt YAZILMAZ (yedek yine alınır). Yuvanın özgün matrisi ilk tuş yazımından önce
    // doğrulanmış okumayla `record_slot_208` tarafından eklenir.
    for slot in [0u8, 1] {
        let mut r = mouse::get_raw(l, MOUSE_GET_KEYMATRIX, Some(slot))?;
        if valid_matrix(&r).is_none() {
            r = mouse::get_raw(l, MOUSE_GET_KEYMATRIX, Some(slot))?;
        }
        if valid_matrix(&r).is_some() {
            put(&keys_key(slot), hex(&r));
        }
    }
    put(
        &MOUSE_GET_FNMATRIX.to_string(),
        hex(&mouse::get_raw(l, MOUSE_GET_FNMATRIX, None)?),
    );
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
    let write_err = |e: String| {
        MouseError::Failed(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("could not write backup: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法写入备份文件：{e}"),
            crate::i18n::Locale::Tr => format!("yedek yazılamadı: {e}"),
        })
    };
    let text = serde_json::to_string_pretty(&doc).map_err(|e| write_err(e.to_string()))?;
    let io = |e: std::io::Error| write_err(e.to_string());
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

/// Yedekteki tuş matrisi kaydının anahtarı: yuva 0 `208`, ötekiler `208_p<yuva>`.
fn keys_key(slot: u8) -> String {
    if slot == 0 {
        "208".to_string()
    } else {
        format!("208_p{slot}")
    }
}

/// Geçerli matris: matrise benzeyen (bayat tampon değil) ve ilk 6 girişte sol tık var.
fn valid_matrix(raw: &[u8; 64]) -> Option<[Code; MATRIX_LEN]> {
    matrix_plausible(raw)
        .then(|| matrix_entries(raw))
        .filter(|e| e[..USER_KEYS].contains(&LEFT_CLICK))
}

/// Yedek dosyasındaki `slot` yuvasının özgün tuş girişleri (0..=5); kayıt yok ya da geçersizse
/// `None`.
pub fn original_keys(path: &Path, slot: u8) -> Option<[Code; USER_KEYS]> {
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let raw = parse_keys_hex(doc.get("fare")?.get(keys_key(slot))?.as_str()?)?;
    let e = valid_matrix(&raw)?;
    let mut k = [[0u8; 4]; USER_KEYS];
    k.copy_from_slice(&e[..USER_KEYS]);
    Some(k)
}

/// ApexPanel'in tuş yazdığı yuvaların listesi (yedek dosyasının kökünde).
const WRITTEN_KEY: &str = "tus_yazilan_yuvalar";

fn written_slots_of(doc: &serde_json::Value) -> Vec<u8> {
    doc.get(WRITTEN_KEY)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default()
}

/// ApexPanel'in daha önce tuş yazdığı yuvalar (ilk tuş yazımında eklenir, yedekten geri yüklemede
/// temizlenir). Dosya okunamazsa boş.
pub fn keys_written_slots(path: &Path) -> Vec<u8> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .map(|d| written_slots_of(&d))
        .unwrap_or_default()
}

/// `keys` alanı boş bir profilde yuvayı döndürülecek özgün ilk 6 giriş: yalnızca ApexPanel'in daha
/// önce tuş yazdığı yuvalar için (kullanıcının başka araçla yaptığı değişikliklere dokunulmaz).
pub fn original_keys_to_restore(path: &Path, slot: u8) -> Option<[Code; USER_KEYS]> {
    keys_written_slots(path)
        .contains(&slot)
        .then(|| original_keys(path, slot))
        .flatten()
}

fn write_doc(path: &Path, doc: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Eski sürümlerin yedek alırken geçersiz 208 okumasına koyduğu işaret.
const INVALID_MARK: &str = "GEÇERSİZ:";

/// Yuvanın tuş matrisini ilk yazımdan önce (doğrulanmış 208 okumasıyla) yedeğe `208`/`208_p<yuva>`
/// olarak ekler ve yuvayı `tus_yazilan_yuvalar` listesine işler. Yedekte yuvanın GEÇERLİ kaydı varsa
/// ASLA ezilmez (yalnızca liste güncellenir). Eski sürümlerin yazdığı `GEÇERSİZ:` işaretli kayıt
/// doğrulanmış okumayla değiştirilir; başka biçimde bozuk kayıt hatadır. Geçersiz okuma ya da
/// yazılamama hatadır (çağıran tuşlara dokunmaz).
pub fn record_slot_208(path: &Path, slot: u8, raw: &[u8; 64]) -> Result<(), MouseError> {
    let io = |m: String| MouseError::Failed(format!("Tuş matrisi yedeği yazılamadı: {m}"));
    let text = std::fs::read_to_string(path).map_err(|e| io(e.to_string()))?;
    let mut doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| io(e.to_string()))?;
    let key = keys_key(slot);
    let fare = doc
        .get_mut("fare")
        .and_then(|f| f.as_object_mut())
        .ok_or_else(|| io("\"fare\" bölümü yok".into()))?;
    let mut changed = false;
    // (kayıt geçerli mi, eski `GEÇERSİZ:` işaretli mi)
    let existing = fare.get(&key).map(|v| {
        let s = v.as_str();
        (
            s.and_then(parse_keys_hex)
                .and_then(|r| valid_matrix(&r))
                .is_some(),
            s.is_some_and(|s| s.trim_start().starts_with(INVALID_MARK)),
        )
    });
    match existing {
        Some((true, _)) => {}
        Some((false, false)) => {
            return Err(io(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!(
                    "backup already has an invalid {key} entry for slot {slot}; buttons left untouched"
                ),
                crate::i18n::Locale::ZhCn => {
                    format!("备份文件中槽位 {slot} 的 {key} 记录无效，已保留按键不变")
                }
                crate::i18n::Locale::Tr => format!(
                    "yedekte yuva {slot} için {key} kaydı var ama geçersiz; tuşlara dokunulmadı"
                ),
            }));
        }
        Some((false, true)) | None => {
            if valid_matrix(raw).is_none() {
                return Err(io(crate::i18n::pick(
                    "208 read is invalid or missing Left Click",
                    "208 读取结果无效或缺少左键点击",
                    "208 okuması geçersiz ya da sol tıksız",
                )
                .into()));
            }
            fare.insert(key, serde_json::Value::String(hex(raw)));
            changed = true;
        }
    }
    let mut written = written_slots_of(&doc);
    if !written.contains(&slot) {
        written.push(slot);
        written.sort_unstable();
        doc[WRITTEN_KEY] = serde_json::json!(written);
        changed = true;
    }
    if changed {
        write_doc(path, &doc).map_err(io)?;
    }
    Ok(())
}

/// Geri yükleme sonrası listeyi `remaining` yuvalarına indirir (boşsa temizler): tuşu geri
/// yüklenemeyen yuvalar "ApexPanel yazdı" olarak işli kalır.
fn set_written_slots(path: &Path, remaining: &[u8]) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    doc[WRITTEN_KEY] = serde_json::json!(remaining);
    write_doc(path, &doc)
}

/// Yedek dosyasından çözülmüş değerler.
struct Backup {
    opts0: MouseOptions,
    /// Etkin olmayan yuvaların yuvaya ilk geçişte eklenen 211'leri (varsa).
    other_opts0: Vec<(u8, MouseOptions)>,
    /// (yuva, 212 kaydı): 0, 1 ve (etkin yuva > 1 ise) etkin yuva; hepsi zorunludur.
    dpi: Vec<(u8, DpiStages)>,
    /// (yuva, tuş girişleri 0..=5): yalnızca geçerli (matrise benzeyen, sol tıklı) kayıtlar.
    keys: Vec<(u8, [Code; USER_KEYS])>,
    /// Geri yüklenemeyen tuş kayıtları için kullanıcıya uyarılar.
    key_warnings: Vec<String>,
}

fn load(path: &Path) -> Result<Backup, MouseError> {
    use crate::i18n::{locale, pick, Locale};
    let bad = |m: String| {
        MouseError::Failed(match locale() {
            Locale::En => format!("Could not read backup: {m}"),
            Locale::ZhCn => format!("无法读取备份：{m}"),
            Locale::Tr => format!("Yedek okunamadı: {m}"),
        })
    };
    let text = std::fs::read_to_string(path).map_err(|e| bad(e.to_string()))?;
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let fare = doc.get("fare").ok_or_else(|| {
        bad(pick("missing \"fare\" section", "缺少“fare”数据段", "\"fare\" bölümü yok").into())
    })?;
    if doc.get("kaynak").and_then(|v| v.as_str()) != Some("apexpanel") {
        return Err(bad(pick(
            "not an ApexPanel backup (\"kaynak\" mismatch)",
            "不是 ApexPanel 备份文件（“kaynak”不匹配）",
            "apexpanel yedeği değil (\"kaynak\" uyuşmuyor)",
        )
        .into()));
    }
    let get = |k: &str| -> Option<[u8; 64]> { parse_hex(fare.get(k)?.as_str()?) };
    let opts0 = get("211")
        .and_then(|r| decode_options0(&r).ok())
        .ok_or_else(|| {
            bad(pick(
                "211 entry is missing or invalid",
                "211 记录缺失或无效",
                "211 kaydı eksik ya da geçersiz",
            )
            .into())
        })?;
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
            .ok_or_else(|| {
                bad(match locale() {
                    Locale::En => format!("{key} entry is missing, corrupted, or from wrong slot"),
                    Locale::ZhCn => format!("{key} 记录缺失、损坏或槽位不匹配"),
                    Locale::Tr => format!("{key} kaydı eksik, bozuk ya da yanlış yuvadan"),
                })
            })?;
        dpi.push((s, d));
    }
    // İsteğe bağlı `211_p<yuva>`: varsa geçerli ve doğru yuvadan olmalı.
    let mut other_opts0 = Vec::new();
    for s in 0..=MAX_SLOT {
        let key = format!("211_p{s}");
        if fare.get(&key).is_none() {
            continue;
        }
        let o = get(&key)
            .filter(|r| r[8] == s)
            .and_then(|r| decode_options0(&r).ok())
            .ok_or_else(|| {
                bad(match locale() {
                    Locale::En => format!("{key} entry is corrupted or from wrong slot"),
                    Locale::ZhCn => format!("{key} 记录损坏或槽位不匹配"),
                    Locale::Tr => format!("{key} kaydı bozuk ya da yanlış yuvadan"),
                })
            })?;
        other_opts0.push((s, o));
    }
    // Tuş matrisi (isteğe bağlı; eski yedeklerde yok): yuva 0 `208`, yuva 1 `208_p1`.
    let mut keys = Vec::new();
    let mut key_warnings = Vec::new();
    for slot in 0..=MAX_SLOT {
        let key = keys_key(slot);
        let entries = fare
            .get(&key)
            .and_then(|v| v.as_str())
            .and_then(parse_keys_hex)
            .and_then(|r| valid_matrix(&r));
        match (fare.get(&key), entries) {
            // Yuva 0 ve 1 her yedekte beklenir; ötekiler yalnızca varsa geri yüklenir.
            (None, _) if slot > 1 => {}
            (None, _) => key_warnings.push(match locale() {
                Locale::En => format!(
                    "Backup has no button matrix entry for slot {slot}; buttons for this slot were not restored"
                ),
                Locale::ZhCn => format!("备份中缺少槽位 {slot} 的按键矩阵记录，该槽位按键未恢复"),
                Locale::Tr => format!(
                    "Yedekte yuva {slot} için tuş matrisi kaydı yok; bu yuvanın tuşları geri yüklenmedi"
                ),
            }),
            (Some(_), Some(e)) => {
                let mut k = [[0u8; 4]; USER_KEYS];
                k.copy_from_slice(&e[..USER_KEYS]);
                keys.push((slot, k));
            }
            (Some(_), None) => key_warnings.push(match locale() {
                Locale::En => format!(
                    "Backup button matrix entry for slot {slot} is invalid or missing Left Click; buttons for this slot were not restored"
                ),
                Locale::ZhCn => {
                    format!("备份中槽位 {slot} 的按键矩阵无效或缺少左键点击，该槽位按键未恢复")
                }
                Locale::Tr => format!(
                    "Yedekteki yuva {slot} tuş matrisi kaydı geçersiz ya da sol tıksız; bu yuvanın tuşları geri yüklenmedi"
                ),
            }),
        }
    }
    Ok(Backup {
        opts0,
        other_opts0,
        dpi,
        keys,
        key_warnings,
    })
}

/// Yuvaya ilk geçişte (o yuvada ilk SET 83'ten önce) okunan 211'i yedeğe `211_p<yuva>` olarak
/// ekler. Yuva zaten yedekteki `211`in yuvasıysa ya da kayıt varsa dokunmaz.
pub fn record_slot_211(path: &Path, slot: u8, raw: &[u8; 64]) -> Result<(), MouseError> {
    let io = |m: String| MouseError::Failed(format!("Yuva yedeği yazılamadı: {m}"));
    if raw[8] != slot || decode_options0(raw).is_err() {
        return Err(io("211 cevabı yuvayla uyuşmuyor".into()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| io(e.to_string()))?;
    let mut doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| io(e.to_string()))?;
    let fare = doc
        .get_mut("fare")
        .and_then(|f| f.as_object_mut())
        .ok_or_else(|| io("\"fare\" bölümü yok".into()))?;
    let key = format!("211_p{slot}");
    let own_slot = fare
        .get("211")
        .and_then(|v| v.as_str())
        .and_then(parse_hex)
        .map(|r| r[8]);
    if fare.contains_key(&key) || own_slot == Some(slot) {
        return Ok(());
    }
    fare.insert(key, serde_json::Value::String(hex(raw)));
    let text = serde_json::to_string_pretty(&doc).map_err(|e| io(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| io(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e.to_string())
    })
}

/// Yedekteki ayarları fareye geri yükler. `211` yedek anındaki etkin yuvayı kapsar (o yuva tam
/// geri yüklenir); öteki yuvaların 211'i yalnızca `211_p<yuva>` varsa (yuvaya ilk geçişte
/// eklenir) geri gelir, yoksa yalnızca DPI kademeleri. Etkin yuva sonda
/// yeniden seçilir. Hiçbir SET gönderilmeden önce tüm yuvaların hedefleri doğrulanır.
pub fn restore_from(l: &dyn MouseLink, path: &Path) -> Result<Vec<String>, MouseError> {
    restore_with(l, path, SETTLE)
}

fn restore_with(
    l: &dyn MouseLink,
    path: &Path,
    settle: std::time::Duration,
) -> Result<Vec<String>, MouseError> {
    let b = load(path)?;
    let a = b.opts0.profile;
    let mut plan: Vec<(u8, Want)> = b
        .dpi
        .iter()
        .filter(|(s, _)| *s != a)
        .map(|(s, d)| {
            let mut w = Want {
                stages: Some(d.stages.clone()),
                stages_y: Some(d.stages_y.clone()),
                colors: Some(d.colors[..d.stages.len()].to_vec()),
                active_stage: Some(d.active),
                ..Want::default()
            };
            // Yuvaya ilk geçişte yedeklenen 211 varsa o yuvanın ayarları da geri gelir.
            if let Some((_, o)) = b.other_opts0.iter().find(|(os, _)| os == s) {
                w.rate_hz = Some(o.report_rate_hz);
                w.debounce_ms = Some(o.debounce_ms);
                w.lift_cutoff = Some(o.lift_cutoff);
                w.angle_snap = Some(o.angle_snap);
                w.x_sensitivity = Some(o.x_sensitivity);
                w.y_sensitivity = Some(o.y_sensitivity);
                w.sleep_s = Some(o.sleep.rf_s).filter(|&v| v <= crate::config::SLEEP_MAX_S);
            }
            (*s, w)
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
            sleep_s: Some(o.sleep.rf_s).filter(|&v| v <= crate::config::SLEEP_MAX_S),
            stages: Some(own.stages.clone()),
            stages_y: Some(own.stages_y.clone()),
            colors: Some(own.colors[..own.stages.len()].to_vec()),
            active_stage: Some(own.active),
        },
    ));
    // Yarım yazma olmasın: önce hepsi doğrulanır.
    for (_, w) in &plan {
        w.validate()?;
    }
    // Kabloda hız üst sınırı (`apply_want` de kırpar): yedek 2.4G'den alınmışsa kullanıcı bilsin.
    let mut warnings = b.key_warnings;
    if let Some(max) = l.max_rate_hz() {
        for (slot, w) in &mut plan {
            if let Some(hz) = w.rate_hz.filter(|&hz| hz > max) {
                warnings.push(format!(
                    "Yuva {slot}: yedekteki tarama hızı {hz} Hz bu bağlantıda desteklenmiyor, \
                     {max} Hz olarak geri yüklendi"
                ));
                w.rate_hz = Some(max);
            }
        }
    }
    for (slot, w) in &plan {
        mouse::apply_want(l, *slot, w, settle, &mut |_, _| Ok(()))?;
    }
    // Tuşlar: kaydı geçerli yuvalar (80 `[1]` yuvayı seçer, etkin yuva fark etmez). Bir yuvanın tuş
    // hatası uyarıya çevrilir ve döngü sürer; cihaz kopması/sürücü/uyku hemen yukarı iletilir.
    // Kabloluda tuş matrisi yazılmaz (80 doğrulanmadı): tuşlar atlanır, yazım listesi değişmez.
    if !l.keys_writable() {
        if !b.keys.is_empty() {
            warnings.push(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("{}; buttons were not restored", mouse::wired_keys_msg()),
                crate::i18n::Locale::ZhCn => format!("{}；未恢复按键映射", mouse::wired_keys_msg()),
                crate::i18n::Locale::Tr => format!("{}; tuşlar geri yüklenmedi", mouse::WIRED_KEYS_MSG),
            });
        }
        return Ok(warnings);
    }
    let mut failed_slots = Vec::new();
    for (slot, codes) in &b.keys {
        match keys::apply_keys(
            l,
            *slot,
            codes,
            settle,
            &mut |_, _| Ok(()),
            keys::KeyMode::Restore,
        ) {
            Ok(_) => {}
            Err(MouseError::Failed(m)) => {
                warnings.push(format!(
                    "Yuva {slot} tuşları geri yüklenemedi ({m}); öteki yuvalara devam edildi"
                ));
                failed_slots.push(*slot);
            }
            Err(e) => return Err(e),
        }
    }
    // Geri yükleme sonrası "ApexPanel tuş yazdı" listesi boşalır; yalnızca ÖNCEDEN listede olup
    // geri yüklenemeyen yuvalar kalır (daha önce yazılmamış yuva listeye girmez).
    let written = keys_written_slots(path);
    failed_slots.retain(|s| written.contains(s));
    if written != failed_slots {
        if let Err(m) = set_written_slots(path, &failed_slots) {
            warnings.push(format!("Yedekteki tuş yazım listesi güncellenemedi: {m}"));
        }
    }
    Ok(warnings)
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
    fn ensure_skips_when_valid_backup_exists() {
        let t = Tmp::new("skip");
        let m = FakeMouse::new();
        let existing = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let before = m.calls();
        let r = ensure_in(&m, &Some(existing.to_string_lossy().into_owned()), &t.0);
        assert_eq!(r, Ok(None));
        assert_eq!(m.calls(), before, "yedek varken fareye dokunulmamalı");
    }

    #[test]
    fn ensure_rejects_fake_or_foreign_backup_files() {
        let t = Tmp::new("fake");
        let m = FakeMouse::new();
        let outside = Tmp::new("outside");
        // Boş JSON, kaynak yok, yanlış ad ve klasör dışı dosya yedek sayılmaz: yeni yedek alınır.
        let junk = [
            (t.0.join("backup-20260101-000000.json"), "{}".to_string()),
            (
                t.0.join("backup-20260101-000001.json"),
                r#"{"kaynak":"baska","fare":{}}"#.to_string(),
            ),
            (t.0.join("notlar.json"), "{}".to_string()),
        ];
        for (p, text) in &junk {
            std::fs::write(p, text).unwrap();
        }
        // Geçerli içerik ama klasör dışında.
        let good = ensure_in(&FakeMouse::new(), &None, &outside.0)
            .unwrap()
            .unwrap();
        for (p, _) in &junk {
            let r = ensure_in(&m, &Some(p.to_string_lossy().into_owned()), &t.0).unwrap();
            let new = r.expect("geçersiz dosya yedek sayılmamalı");
            assert!(new.starts_with(&t.0) && new != *p);
            std::fs::remove_file(&new).unwrap();
        }
        let r = ensure_in(&m, &Some(good.to_string_lossy().into_owned()), &t.0).unwrap();
        assert!(r.is_some(), "klasör dışı dosya yedek sayılmaz");
    }

    #[test]
    fn ensure_reuses_oldest_valid_backup_instead_of_taking_new_one() {
        let t = Tmp::new("oldest");
        let m = FakeMouse::new();
        let first = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let later = t.0.join("backup-29990101-000000.json");
        std::fs::copy(&first, &later).unwrap();
        let before = m.calls();
        // Config'te yol yok/yanlış: yeni yedek (değişmiş fareyi saklar) yerine en eskisi.
        let r = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        assert_eq!(r, first);
        assert_eq!(m.calls(), before);
    }

    #[test]
    fn slot1_211_recorded_on_first_switch_and_restored() {
        let t = Tmp::new("slot1");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let p = crate::config::Profile {
            report_rate_hz: 8000,
            dpi_stages: vec![1200, 2400],
            ..crate::config::Profile::default()
        };
        let mut rec = |s: u8, raw: &[u8; 64]| record_slot_211(&path, s, raw);
        mouse::apply_want(&m, 1, &Want::from_profile(&p), Duration::ZERO, &mut rec).unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let rec1 = parse_hex(doc["fare"]["211_p1"].as_str().unwrap()).unwrap();
        assert_eq!((rec1[8], rec1[9]), (1, apex_proto::rate_code(500).unwrap()));
        // Yuva 0'ın 211'i zaten "211" kaydında: ek kayıt yok.
        assert!(doc["fare"].get("211_p0").is_none());
        // Yuva 1 8000 Hz'e yazıldı; geri yükleme 500 Hz'e döndürür ve yuva 0'da bırakır.
        assert_eq!(m.0.borrow().o0[1][9], apex_proto::rate_code(8000).unwrap());
        restore_with(&m, &path, Duration::ZERO).unwrap();
        assert_eq!(m.0.borrow().o0[1][9], apex_proto::rate_code(500).unwrap());
        assert_eq!(m.0.borrow().active, 0);
        // İkinci kayıt çağrısı var olanı değiştirmez.
        record_slot_211(&path, 1, &rec1).unwrap();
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
        assert!(doc["fare"]["208_p1"]
            .as_str()
            .unwrap()
            .starts_with("01 00 F0"));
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

    fn doc_of(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn restore_backup_restores_keys() {
        let t = Tmp::new("keys");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Yedek her iki yuvanın matrisini taşır.
        let doc = doc_of(&path);
        assert!(doc["fare"]["208"].is_string() && doc["fare"]["208_p1"].is_string());
        // Tuşlar sonradan değişti (yuva 0'da ileri, yuva 1'de sağ tık) ve 6..16 girişine dokunulmadı.
        {
            let mut s = m.0.borrow_mut();
            s.keys[0][3] = [1, 0, 0xF3, 0];
            s.keys[1][1] = [0, 0, 0, 0];
            s.key_writes.clear();
        }
        let w = restore_with(&m, &path, Duration::ZERO).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let s = m.0.borrow();
        assert_eq!(s.keys[0], default_matrix());
        assert_eq!(s.keys[1], default_matrix());
        // Yalnızca değişen iki giriş yazıldı.
        assert_eq!(
            s.key_writes,
            vec![(0, 3, [1, 0, 0xF4, 0]), (1, 1, [1, 0, 0xF1, 0])]
        );
    }

    fn flat(m: &[Code; MATRIX_LEN]) -> [u8; 64] {
        let mut raw = [0u8; 64];
        for (i, e) in m.iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(e);
        }
        raw
    }

    #[test]
    fn ensure_skips_invalid_keymatrix_and_record_fills_it_before_first_write() {
        for bad in [[[0u8; 4]; 16], {
            // Sol tıksız ama matrise benzeyen.
            let mut k = default_matrix();
            k[0] = [1, 0, 0xF1, 0];
            k
        }] {
            for slot in [0usize, 1] {
                let t = Tmp::new("badmatrix");
                let m = FakeMouse::new();
                m.0.borrow_mut().keys[slot] = bad;
                // Yedek yine alınır (ayarlar yazılabilir) ...
                let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
                assert!(valid_backup(&path, &t.0));
                // ... geçersiz okuma bir kez yeniden denendi (geçersiz yuvada iki, ötekinde bir 208).
                let reads = m.0.borrow().log.iter().filter(|(c, _)| *c == 208).count();
                assert_eq!(reads, 3);
                let doc = doc_of(&path);
                let (bad_key, good_key) = if slot == 0 {
                    ("208", "208_p1")
                } else {
                    ("208_p1", "208")
                };
                // Geçersiz okuma kayda girmez (GEÇERSİZ işareti yazılmaz).
                assert!(doc["fare"].get(bad_key).is_none());
                assert!(doc["fare"][good_key]
                    .as_str()
                    .unwrap()
                    .starts_with("01 00 F0"));
                assert!(original_keys(&path, slot as u8).is_none());
                assert!(original_keys(&path, 1 - slot as u8).is_some());
                // Geçersiz okuma kayıt olarak eklenmez.
                assert!(record_slot_208(&path, slot as u8, &flat(&bad)).is_err());
                assert!(doc_of(&path)["fare"].get(bad_key).is_none());
                // İlk tuş yazımından önceki doğrulanmış okuma kaydı ekler; yuva kilitlenmez.
                record_slot_208(&path, slot as u8, &flat(&default_matrix())).unwrap();
                assert_eq!(
                    original_keys(&path, slot as u8),
                    Some(default_matrix()[..USER_KEYS].try_into().unwrap())
                );
            }
        }
    }

    #[test]
    fn record_slot_208_replaces_only_legacy_invalid_mark() {
        let t = Tmp::new("legacy-invalid");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Eski sürümün yazdığı işaretli kayıt (yuva 0) ve başka biçimde bozuk kayıt (yuva 1).
        let mut doc = doc_of(&path);
        doc["fare"]["208"] = serde_json::json!(format!("GEÇERSİZ: {}", hex(&[0u8; 64])));
        doc["fare"]["208_p1"] = serde_json::json!("bozuk");
        std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        let good = flat(&default_matrix());
        // İşaretli kayıt geçersiz okumayla değiştirilmez ...
        assert!(record_slot_208(&path, 0, &[0u8; 64]).is_err());
        assert!(doc_of(&path)["fare"]["208"]
            .as_str()
            .unwrap()
            .starts_with("GEÇERSİZ:"));
        // ... doğrulanmış okumayla değiştirilir ve yuva listeye girer.
        record_slot_208(&path, 0, &good).unwrap();
        assert_eq!(doc_of(&path)["fare"]["208"].as_str().unwrap(), hex(&good));
        assert_eq!(keys_written_slots(&path), vec![0]);
        // Artık geçerli kayıt: başka bir okuma onu ASLA ezmez.
        let mut changed = default_matrix();
        changed[3] = [1, 0, 0xF3, 0];
        record_slot_208(&path, 0, &flat(&changed)).unwrap();
        assert_eq!(doc_of(&path)["fare"]["208"].as_str().unwrap(), hex(&good));
        // İşaretsiz bozuk kayıt değiştirilmez: hata, kayıt olduğu gibi.
        assert!(record_slot_208(&path, 1, &good).is_err());
        assert_eq!(doc_of(&path)["fare"]["208_p1"], "bozuk");
    }

    #[test]
    fn written_slots_list_gates_original_restore_and_restore_clears_it() {
        let t = Tmp::new("written");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        assert!(keys_written_slots(&path).is_empty());
        // Yazılmamış yuvada özgün matrise dönüş yok (kullanıcının dış değişikliğine dokunulmaz).
        assert!(original_keys_to_restore(&path, 1).is_none());
        let mut raw = [0u8; 64];
        for (i, e) in default_matrix().iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(e);
        }
        record_slot_208(&path, 1, &raw).unwrap();
        assert_eq!(keys_written_slots(&path), vec![1]);
        assert!(original_keys_to_restore(&path, 1).is_some());
        assert!(original_keys_to_restore(&path, 0).is_none());
        // Özgün kayıt değişmez; ikinci çağrı listeyi çoğaltmaz.
        let before = doc_of(&path)["fare"]["208_p1"].clone();
        record_slot_208(&path, 1, &raw).unwrap();
        assert_eq!(doc_of(&path)["fare"]["208_p1"], before);
        assert_eq!(keys_written_slots(&path), vec![1]);
        // Yedekten geri yükleme listeyi boşaltır.
        restore_with(&m, &path, Duration::ZERO).unwrap();
        assert!(keys_written_slots(&path).is_empty());
        assert!(valid_backup(&path, &t.0));
    }

    #[test]
    fn restore_on_wired_link_clamps_rate_and_warns() {
        use apex_proto::rate_code;
        let t = Tmp::new("wiredrate");
        let m = FakeMouse::new();
        m.0.borrow_mut().o0[0][9] = rate_code(4000).unwrap();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Fare sonradan 500 Hz'e alındı; yedek 2.4G'den 4000 Hz ile alınmıştı.
        m.0.borrow_mut().o0[0][9] = rate_code(500).unwrap();
        let wired = WiredFake {
            mouse: std::rc::Rc::new(m),
            write: true,
        };
        let w = restore_with(&wired, &path, Duration::ZERO).unwrap();
        assert!(
            w.iter()
                .any(|x| x.contains("4000 Hz") && x.contains("1000 Hz")),
            "{w:?}"
        );
        assert_eq!(
            wired.mouse.0.borrow().o0[0][9],
            rate_code(1000).unwrap(),
            "1000 Hz üstü kabloda yazılmadı"
        );
        // Alıcıda (sınırsız) aynı yedek 4000 Hz olarak geri yüklenir, uyarı yok.
        let m2 = FakeMouse::new();
        m2.0.borrow_mut().o0[0][9] = rate_code(500).unwrap();
        let w = restore_with(&m2, &path, Duration::ZERO).unwrap();
        assert!(w.iter().all(|x| !x.contains("Hz")), "{w:?}");
        assert_eq!(m2.0.borrow().o0[0][9], rate_code(4000).unwrap());
    }

    #[test]
    fn apexprobe_style_yankisiz_key_records_are_readable() {
        let t = Tmp::new("yankisiz");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let mut doc = doc_of(&path);
        for k in ["208", "208_p1"] {
            let v = doc["fare"][k].as_str().unwrap().to_string();
            doc["fare"][k] = serde_json::Value::String(format!("YANKISIZ: {v}"));
        }
        std::fs::write(&path, doc.to_string()).unwrap();
        assert!(original_keys(&path, 0).is_some() && original_keys(&path, 1).is_some());
        // Kayıt var ve geçerli: yazılan yuva listesi güncellenir, kayıt ezilmez.
        let mut raw = [0u8; 64];
        for (i, e) in default_matrix().iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(e);
        }
        record_slot_208(&path, 1, &raw).unwrap();
        assert!(doc_of(&path)["fare"]["208_p1"]
            .as_str()
            .unwrap()
            .starts_with("YANKISIZ:"));
        // Geri yüklemede tuşlar atlanmaz.
        m.0.borrow_mut().keys[0][3] = [1, 0, 0xF3, 0];
        let w = restore_with(&m, &path, Duration::ZERO).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(m.0.borrow().keys[0], default_matrix());
        // Yankılı kayıtlarda (211) önek kabul EDİLMEZ.
        let mut doc = doc_of(&path);
        let v = doc["fare"]["211"].as_str().unwrap().to_string();
        doc["fare"]["211"] = serde_json::Value::String(format!("YANKISIZ: {v}"));
        std::fs::write(&path, doc.to_string()).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn failed_restore_slot_not_previously_written_is_not_added_to_list() {
        let t = Tmp::new("failedlist");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let mut raw = [0u8; 64];
        for (i, e) in default_matrix().iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(e);
        }
        record_slot_208(&path, 0, &raw).unwrap();
        assert_eq!(keys_written_slots(&path), vec![0]);
        // Yuva 1 (hiç yazılmadı) geri yüklenemiyor; yuva 0 başarılı.
        m.0.borrow_mut().keys[1] = [[0; 4]; 16];
        let w = restore_with(&m, &path, Duration::ZERO).unwrap();
        assert!(w.iter().any(|x| x.contains("Yuva 1 tuşları")), "{w:?}");
        assert!(keys_written_slots(&path).is_empty());
    }

    #[test]
    fn restore_continues_with_next_slot_when_one_slot_keys_fail() {
        let t = Tmp::new("slotfail");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Yuva 0'ın matrisi bozuk (geçersiz okuma): o yuvanın tuşu uyarıya döner; yuva 1 yine
        // geri yüklenir.
        m.0.borrow_mut().keys[0] = [[0; 4]; 16];
        m.0.borrow_mut().keys[1][3] = [1, 0, 0xF3, 0];
        record_slot_208(&path, 0, &[1u8, 0, 0xF0, 0].repeat(16).try_into().unwrap()).unwrap();
        let w = restore_with(&m, &path, Duration::ZERO).unwrap();
        assert!(
            w.iter()
                .any(|x| x.contains("Yuva 0 tuşları geri yüklenemedi")),
            "{w:?}"
        );
        assert_eq!(m.0.borrow().keys[1], default_matrix());
        // Başarısız yuva "ApexPanel yazdı" listesinde kalır.
        assert_eq!(keys_written_slots(&path), vec![0]);
    }

    #[test]
    fn record_slot_208_adds_missing_record_and_never_overwrites_valid_one() {
        let t = Tmp::new("rec208");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let mut doc = doc_of(&path);
        doc["fare"].as_object_mut().unwrap().remove("208_p1");
        std::fs::write(&path, doc.to_string()).unwrap();
        assert!(original_keys(&path, 1).is_none());
        let mut raw = [0u8; 64];
        for (i, e) in default_matrix().iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(e);
        }
        // Geçersiz okuma yazılmaz.
        assert!(record_slot_208(&path, 1, &[0u8; 64]).is_err());
        assert!(original_keys(&path, 1).is_none());
        record_slot_208(&path, 1, &raw).unwrap();
        let orig = original_keys(&path, 1).unwrap();
        assert_eq!(orig[3], [1, 0, 0xF4, 0]);
        // Geçerli kayıt varken sonraki (değişmiş) okuma onu ezmez.
        let mut changed = raw;
        changed[12..16].copy_from_slice(&[1, 0, 0xF3, 0]);
        record_slot_208(&path, 1, &changed).unwrap();
        assert_eq!(original_keys(&path, 1).unwrap(), orig);
        // Eski kayıt biçimi sürüyor: dosya hâlâ geçerli yedek.
        assert!(valid_backup(&path, &t.0));
    }

    #[test]
    fn restore_old_backup_without_keymatrix_warns_and_skips_keys() {
        let t = Tmp::new("oldkeys");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        m.0.borrow_mut().keys[0][3] = [1, 0, 0xF3, 0];
        // Hiç 208 kaydı yok (eski yedek): iki yuva için de uyarı, tuşlara dokunulmaz.
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let fare = doc["fare"].as_object_mut().unwrap();
        fare.remove("208");
        fare.remove("208_p1");
        let old = t.0.join("old.json");
        std::fs::write(&old, doc.to_string()).unwrap();
        let w = restore_with(&m, &old, Duration::ZERO).unwrap();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w.iter().all(|x| x.contains("tuş")), "{w:?}");
        assert!(m.0.borrow().key_writes.is_empty());
        assert_eq!(m.0.borrow().keys[0][3], [1, 0, 0xF3, 0]);
        // Yalnızca yuva 0 kaydı (gerçek eski yedek biçimi): yuva 0 geri gelir, yuva 1 için uyarı.
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["fare"].as_object_mut().unwrap().remove("208_p1");
        std::fs::write(&old, doc.to_string()).unwrap();
        let w = restore_with(&m, &old, Duration::ZERO).unwrap();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("yuva 1"), "{w:?}");
        assert_eq!(m.0.borrow().keys[0], default_matrix());
    }

    #[test]
    fn restore_skips_keymatrix_without_left_click_or_garbage() {
        let t = Tmp::new("badkeys");
        let m = FakeMouse::new();
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let mut doc = doc_of(&path);
        let mut raw = parse_hex(doc["fare"]["208"].as_str().unwrap()).unwrap();
        raw[..4].copy_from_slice(&[0, 0, 0, 0]); // sol tık yok
        doc["fare"]["208"] = serde_json::Value::String(hex(&raw));
        doc["fare"]["208_p1"] = serde_json::Value::String("HATA: x".into());
        let bad = t.0.join("bad.json");
        std::fs::write(&bad, doc.to_string()).unwrap();
        m.0.borrow_mut().keys[0][3] = [1, 0, 0xF3, 0];
        let w = restore_with(&m, &bad, Duration::ZERO).unwrap();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            m.0.borrow().key_writes.is_empty(),
            "sol tıksız matris yazılmaz"
        );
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

    #[test]
    fn backup_and_restore_preserve_sparse_212_xy_and_rgb() {
        let t = Tmp::new("sparse-restore");
        let m = FakeMouse::new();
        let custom_colors = apex_proto::DEFAULT_STAGE_COLORS;
        {
            let mut s = m.0.borrow_mut();
            let mut live = reply_212(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
            live[28..30].copy_from_slice(&1400u16.to_le_bytes());
            for (i, rgb) in custom_colors.into_iter().enumerate() {
                live[40 + 3 * i..43 + 3 * i].copy_from_slice(&rgb);
            }
            s.o1[0] = live;
        }
        let path = ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Fare üstündeki değerleri boz, sonra yedekten geri yükle.
        m.0.borrow_mut().o1[0] = reply_212(&[400, 1600], 0);
        restore_with(&m, &path, Duration::ZERO).unwrap();
        let (_, restored) = mouse::read_212(&m, 0).unwrap();
        assert_eq!(restored.active, 2);
        assert_eq!(restored.stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(restored.stages_y, vec![0, 800, 1400, 0, 0, 0, 0, 0]);
        assert_eq!(restored.colors, custom_colors);
    }
}
