//! Tuş matrisini (208/80) okuma ve doğrulamalı yazma. Cihazda doğrulandı (2026-12-13): 208 ve
//! 80 `[1]` yuvayı seçer (etkin yuvadan bağımsız); yazma geri okumayla görülür, SET'e ack yok.

use super::mouse::{self, ApplyOutcome, MouseError, MouseLink, MAX_SLOT};
use crate::config::Profile;
use apex_proto::cmd::MOUSE_GET_KEYMATRIX;
use apex_proto::keys::{
    build_set_key, code_to_hex, entry_kind_known, is_supported, matrix_entries, matrix_plausible,
    parse_code_hex, LEFT_CLICK, MATRIX_LEN, USER_KEYS,
};
use std::time::Duration;

pub type Code = [u8; 4];

/// Yuvanın 16 girişini okur. Cevap komut yankısı taşımaz (geçerlilik röle hazır olmasına ve
/// `matrix_plausible`a dayanır); bayat/boş tampon hata sayılır.
pub fn read_matrix(l: &dyn MouseLink, slot: u8) -> Result<[Code; MATRIX_LEN], MouseError> {
    if slot > MAX_SLOT {
        return Err(MouseError::Failed(
            crate::i18n::pick("slot must be 0..=7", "槽位必须在 0..=7 之间", "yuva 0..=7 olmalı")
                .into(),
        ));
    }
    let r = mouse::get_raw(l, MOUSE_GET_KEYMATRIX, Some(slot))?;
    if !matrix_plausible(&r) {
        return Err(MouseError::Failed(
            crate::i18n::pick(
                "invalid 208 reply (stale or empty buffer)",
                "208 响应无效（陈旧或空缓冲区）",
                "208 cevabı geçersiz (bayat ya da boş tampon)",
            )
            .into(),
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
    use crate::i18n::{locale, Locale};
    if p.keys.is_empty() {
        return Ok(None);
    }
    let name = &p.name;
    let bad = || {
        MouseError::Failed(match locale() {
            Locale::En => format!(
                "Profile '{name}': invalid button bindings (expected 6 entries formatted as \"01 00 F0 00\")"
            ),
            Locale::ZhCn => {
                format!("配置“{name}”：按键映射格式无效（需 6 项“01 00 F0 00”格式）")
            }
            Locale::Tr => format!(
                "Profil '{name}': tuş atamaları geçersiz (6 giriş ve \"01 00 F0 00\" biçimi gerekir)"
            ),
        })
    };
    if p.keys.len() != USER_KEYS {
        return Err(bad());
    }
    let mut out = [[0u8; 4]; USER_KEYS];
    for (o, k) in out.iter_mut().zip(&p.keys) {
        *o = parse_code_hex(k).ok_or_else(bad)?;
        if !is_supported(*o) {
            let bad_hex = code_to_hex(*o);
            return Err(MouseError::Failed(match locale() {
                Locale::En => format!("Profile '{name}': unsupported key code ({bad_hex})"),
                Locale::ZhCn => format!("配置“{name}”：不支持的按键代码（{bad_hex}）"),
                Locale::Tr => format!("Profil '{name}': desteklenmeyen tuş kodu ({bad_hex})"),
            }));
        }
    }
    Ok(Some(out))
}

/// Yazmadan önce çağrılır: (yuva, o yuvanın doğrulanmış, yazılmadan önceki 208 cevabı). `Err`
/// yazmayı durdurur (yedeğe özgün matris eklenemediyse tuşlara dokunulmaz).
pub type KeyObserver<'a> = &'a mut dyn FnMut(u8, &[u8; 64]) -> Result<(), MouseError>;

/// Uygulama sırasındaki tuş bağlamı: yedeğe kayıt kancası, (profilin `keys` alanı boşsa) yuvanın
/// yedekteki özgün ilk 6 girişi ve kullanıcıya gidecek uyarılar.
pub struct KeyHooks<'a> {
    pub record: KeyObserver<'a>,
    pub original: Option<[Code; USER_KEYS]>,
    pub warnings: Vec<String>,
}

impl<'a> KeyHooks<'a> {
    pub fn new(record: KeyObserver<'a>, original: Option<[Code; USER_KEYS]>) -> Self {
        Self {
            record,
            original,
            warnings: Vec::new(),
        }
    }
}

/// `apply_keys` kipi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMode {
    /// Profil uygulaması: `want`ın her girişi desteklenen bir tür (`is_supported`) olmalı ve
    /// yazmadan önceki matriste sol tık bulunmalı.
    Apply,
    /// `keys` boş profilde yedekteki özgün matrise dönüş: girişler tanımlı herhangi bir tür olabilir
    /// (makro dahil), ama `Apply` gibi yazmadan önceki matriste sol tık bulunmalıdır.
    Original,
    /// Yedekten geri yükleme: `want` yedekteki özgün girişlerdir (tanımlı her tür olabilir);
    /// mevcut matriste sol tık olmasa da yazılır (önce sol tık girişi, doğrulamalı). Matrisin
    /// kendisi `read_matrix` ile geçerli olmalıdır.
    Restore,
}

/// Cihaz kopması ya da orijinal sürücü: hemen durulur, geri alma ve okuma yapılmaz.
fn is_fatal(e: &MouseError) -> bool {
    matches!(e, MouseError::Driver | MouseError::Dead(_))
}

fn flatten(m: &[Code; MATRIX_LEN]) -> [u8; 64] {
    let mut r = [0u8; 64];
    for (i, c) in m.iter().enumerate() {
        r[4 * i..4 * i + 4].copy_from_slice(c);
    }
    r
}

/// `idx` girişlerini `values`taki değerlerle yazar (her paket bir giriş); gönderilen (gönderimi
/// denenen) her giriş `sent`e eklenir. Cihaz kopması ve sürücü hatası hemen yukarı iletilir.
fn write_entries(
    l: &dyn MouseLink,
    slot: u8,
    idx: &[usize],
    values: &[Code; USER_KEYS],
    settle: Duration,
    sent: &mut Vec<usize>,
) -> Result<u8, MouseError> {
    // Tüm paketler gönderimden ÖNCE kurulur.
    let packets = idx
        .iter()
        .map(|&i| build_set_key(slot, i as u8, values[i]))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| MouseError::Failed(e.to_string()))?;
    for (&i, p) in idx.iter().zip(&packets) {
        sent.push(i);
        mouse::send_set(l, p)?;
        std::thread::sleep(settle);
    }
    Ok(packets.len() as u8)
}

fn rollback_stopped_msg() -> &'static str {
    crate::i18n::pick(
        "rollback incomplete (remaining entries left untouched); restore buttons from backup",
        "回滚未完成（其余按键未改动），请从备份恢复按键",
        "geri alma tamamlanamadı (kalan girişlere dokunulmadı), tuşları yedekten geri yükleyin",
    )
}

/// Gönderilen girişleri (`sent`; okumaya güvenilmez) `before` değerlerine döndürür, iki aşamada:
/// önce sol tıkı geri getiren girişler yazılır ve okunarak doğrulanır; doğrulanmazsa ya da yazma
/// hata verirse kalan girişlere dokunulmaz. `Driver`/`Dead` hemen yukarı iletilir.
fn rollback(
    l: &dyn MouseLink,
    slot: u8,
    before: &[Code; MATRIX_LEN],
    sent: &[usize],
    settle: Duration,
) -> Result<&'static str, MouseError> {
    let mut all = sent.to_vec();
    all.sort_unstable();
    all.dedup();
    let (lc, other): (Vec<usize>, Vec<usize>) =
        all.into_iter().partition(|&i| before[i] == LEFT_CLICK);
    for group in [lc, other] {
        if group.is_empty() {
            continue;
        }
        for &i in &group {
            let Ok(p) = build_set_key(slot, i as u8, before[i]) else {
                return Ok(rollback_stopped_msg());
            };
            match mouse::send_set(l, &p) {
                Ok(()) => {}
                Err(e) if is_fatal(&e) => return Err(e),
                Err(_) => return Ok(rollback_stopped_msg()),
            }
            std::thread::sleep(settle);
        }
        match read_matrix(l, slot) {
            Ok(m) if group.iter().all(|&i| m[i] == before[i]) => {}
            Err(e) if is_fatal(&e) => return Err(e),
            _ => return Ok(rollback_stopped_msg()),
        }
    }
    Ok(crate::i18n::pick(
        "original button values were restored and verified",
        "原始按键设置已回滚并校验成功",
        "özgün tuş değerleri geri yazıldı ve doğrulandı",
    ))
}

/// `slot` yuvasının 0..=5 girişlerini `want` yapar: yalnızca farklı girişler 80 ile yazılır, sonra
/// 208 yeniden okunup doğrulanır (0..=5 istenen değerde, 6..=15 öncekiyle aynı).
///
/// Güvenlik kuralları: `want`ta sol tık yoksa aygıta yazılmaz; `Apply` kipinde `want`ın her girişi
/// desteklenen bir tür olmalı ve yazmadan önceki (doğrulanmış) matriste sol tık bulunmalı.
/// Sol tık yer değiştiriyorsa önce yeni sol tık girişi yazılıp geri okumayla doğrulanır, ancak
/// ondan sonra eskisi ezilir. Yazma hatasında ya da uyuşmazlıkta GÖNDERİLEN girişler özgün
/// değerlere döndürülür (iki aşamalı, bkz. `rollback`) ve hata verilir (yazmadan sonraki okuma
/// geçersiz cevap verirse de; uykuda `Asleep` olduğu gibi döner); yazmadan önceki matriste
/// sol tık yoksa (`Restore`) geri alma yapılmaz. `Driver`/`Dead` görülürse hiçbir geri alma ya da
/// okuma yapmadan hemen yukarı iletilir. Yazmadan önce `obs` (özgün matrisin yedeğe işlenmesi)
/// çağrılır; hata verirse yazılmaz.
pub fn apply_keys(
    l: &dyn MouseLink,
    slot: u8,
    want: &[Code; USER_KEYS],
    settle: Duration,
    obs: KeyObserver,
    mode: KeyMode,
) -> Result<ApplyOutcome, MouseError> {
    if !l.writable() {
        return Err(MouseError::Failed(mouse::wired_write_msg().into()));
    }
    if !l.keys_writable() {
        return Err(MouseError::Failed(mouse::wired_keys_msg().into()));
    }
    if slot > MAX_SLOT {
        return Err(MouseError::Failed(
            crate::i18n::pick("slot must be 0..=7", "槽位必须在 0..=7 之间", "yuva 0..=7 olmalı")
                .into(),
        ));
    }
    if !want.contains(&LEFT_CLICK) {
        return Err(MouseError::Failed(
            crate::i18n::pick(
                "Left Click is not assigned; button bindings were not applied",
                "未分配左键点击，未下发按键映射",
                "Sol tık atanmamış; tuş atamaları uygulanmadı",
            )
            .into(),
        ));
    }
    let allowed = |c: &Code| match mode {
        KeyMode::Apply => is_supported(*c),
        KeyMode::Restore | KeyMode::Original => entry_kind_known(*c),
    };
    if !want.iter().all(allowed) {
        return Err(MouseError::Failed(
            crate::i18n::pick(
                "Unsupported key code present; button bindings were not applied",
                "包含不支持的按键代码，未下发按键映射",
                "Desteklenmeyen tuş kodu var; tuş atamaları uygulanmadı",
            )
            .into(),
        ));
    }
    let before = read_matrix(l, slot)?;
    let had_left_click = before[..USER_KEYS].contains(&LEFT_CLICK);
    if mode != KeyMode::Restore && !had_left_click {
        return Err(MouseError::Failed(
            crate::i18n::pick(
                "Current mouse button matrix has no Left Click; buttons left untouched",
                "鼠标当前按键矩阵中缺少左键点击，已保留原按键不变",
                "Farenin mevcut tuş matrisinde sol tık yok; tuşlara dokunulmadı",
            )
            .into(),
        ));
    }
    let changed: Vec<usize> = (0..USER_KEYS).filter(|&i| before[i] != want[i]).collect();
    if changed.is_empty() {
        return Ok(ApplyOutcome::Unchanged);
    }
    obs(slot, &flatten(&before))?;
    // Sol tıkı kazanan girişler ayrı bir ilk aşamadır: yazılır ve doğrulanır, ondan sonra
    // geri kalanı (sol tıkı kaybeden giriş dahil) yazılır.
    let (gaining, rest): (Vec<usize>, Vec<usize>) = changed
        .iter()
        .partition(|&&i| want[i] == LEFT_CLICK && before[i] != LEFT_CLICK);
    let phases: Vec<Vec<usize>> = if gaining.is_empty() || rest.is_empty() {
        vec![changed]
    } else {
        vec![gaining, rest]
    };
    let undo = |sent: &[usize]| -> Result<&'static str, MouseError> {
        if had_left_click {
            rollback(l, slot, &before, sent, settle)
        } else {
            Ok(crate::i18n::pick(
                "rollback skipped (previous matrix had no Left Click)",
                "未执行回滚（原按键矩阵无左键点击）",
                "geri alma yapılmadı (önceki matriste sol tık yoktu)",
            ))
        }
    };
    let mut expected = before;
    let mut packets = 0u8;
    let mut sent: Vec<usize> = Vec::new();
    for phase in &phases {
        match write_entries(l, slot, phase, want, settle, &mut sent) {
            Ok(n) => packets += n,
            Err(e) if is_fatal(&e) => return Err(e),
            Err(e) => {
                let state = undo(&sent)?;
                return Err(MouseError::Failed(match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("write error ({e}); {state}"),
                    crate::i18n::Locale::ZhCn => format!("写入失败（{e}）；{state}"),
                    crate::i18n::Locale::Tr => format!("yazma hatası ({e}); {state}"),
                }));
            }
        }
        for &i in phase {
            expected[i] = want[i];
        }
        // Geri okuma: yeniden deneme yok; uyuşmazlık hatadır. Okuma başarısızsa (bayat/boş tampon)
        // durum bilinmez: uyuşmazlık gibi gönderilenler geri alınır. Uyku geri alınamaz (SET'ler
        // doğrulanamaz); `Uyku` olduğu gibi döner, bekleyen profil farkı yeniden çıkarır.
        let after = match read_matrix(l, slot) {
            Ok(m) => m,
            Err(e) if is_fatal(&e) || e == MouseError::Asleep => return Err(e),
            Err(e) => {
                let state = undo(&sent)?;
                return Err(MouseError::Failed(match crate::i18n::locale() {
                    crate::i18n::Locale::En => {
                        format!("verification failed: readback failed after write ({e}); {state}")
                    }
                    crate::i18n::Locale::ZhCn => {
                        format!("校验失败：写入后回读失败（{e}）；{state}")
                    }
                    crate::i18n::Locale::Tr => {
                        format!("doğrulanamadı: yazmadan sonra geri okuma başarısız ({e}); {state}")
                    }
                }));
            }
        };
        if after != expected {
            let bad: Vec<usize> = (0..MATRIX_LEN)
                .filter(|&i| after[i] != expected[i])
                .collect();
            let state = undo(&sent)?;
            return Err(MouseError::Failed(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!(
                    "verification failed: button entries mismatch on readback (entries {bad:?}); {state}"
                ),
                crate::i18n::Locale::ZhCn => {
                    format!("校验失败：按键回读不一致（索引 {bad:?}）；{state}")
                }
                crate::i18n::Locale::Tr => format!(
                    "doğrulanamadı: tuş girişleri geri okumayla uyuşmuyor (girişler {bad:?}); {state}"
                ),
            }));
        }
    }
    Ok(ApplyOutcome::Written { packets })
}

#[cfg(test)]
mod tests {
    use super::super::mouse::fake::*;
    use super::*;

    const Z: Duration = Duration::ZERO;

    fn ap(
        l: &dyn MouseLink,
        slot: u8,
        want: &[Code; USER_KEYS],
    ) -> Result<ApplyOutcome, MouseError> {
        apply_keys(l, slot, want, Z, &mut |_, _| Ok(()), KeyMode::Apply)
    }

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
        assert_eq!(ap(&m, 0, &defaults()), Ok(ApplyOutcome::Unchanged));
        assert!(m.sets().is_empty());
        // Yalnızca 3. girişi (ileri) "geri"ye çevir: tek paket, doğru yuva/indeks/kod.
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert_eq!(ap(&m, 1, &want), Ok(ApplyOutcome::Written { packets: 1 }));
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
        assert_eq!(ap(&m, 1, &want2), Ok(ApplyOutcome::Written { packets: 2 }));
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
        let e = ap(&m, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("doğrulanamadı")),
            "{e:?}"
        );
        // Yazma 7. girişi de bozarsa (kenar etki) hata ve özgün değerler geri yazılır.
        let m = FakeMouse::new();
        m.0.borrow_mut().key_collateral = true;
        let e = ap(&m, 0, &want).unwrap_err();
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
            ap(&m, 0, &want),
            Err(MouseError::Failed(t)) if t.contains("Sol tık")
        ));
        assert_eq!(m.calls(), 0, "sol tıksız atama aygıta hiç dokunmamalı");
        // Sol tık başka girişe taşınırsa yazılabilir.
        let mut moved = defaults();
        moved[0] = [1, 0, 0xF1, 0];
        moved[1] = LEFT_CLICK;
        assert_eq!(ap(&m, 0, &moved), Ok(ApplyOutcome::Written { packets: 2 }));
        // Sol tık hiçbir anda kaybolmaz: kazanan giriş (1) önce, eski yeri (0) sonra yazılır.
        let idx: Vec<u8> = writes(&m).iter().map(|w| w.1).collect();
        assert_eq!(idx, vec![1, 0]);
    }

    #[test]
    fn apply_keys_refuses_read_only_link_and_bad_slot_and_sleep() {
        let ro = ReadOnlyFake(FakeMouse::new());
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert!(ap(&ro, 0, &want).is_err());
        assert!(ro.0.sets().is_empty());
        let m = FakeMouse::new();
        assert!(ap(&m, MAX_SLOT + 1, &want).is_err());
        assert_eq!(m.calls(), 0);
        m.set_asleep(true);
        assert_eq!(ap(&m, 0, &want), Err(MouseError::Asleep));
        assert!(m.sets().is_empty());
    }

    #[test]
    fn stale_or_empty_matrix_reply_is_rejected() {
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0] = [[0; 4]; 16];
        assert!(matches!(read_matrix(&m, 0), Err(MouseError::Failed(_))));
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert!(ap(&m, 0, &want).is_err());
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
        // Makro gibi desteklenmeyen tür aygıta gitmeden reddedilir.
        p.keys = defaults().iter().map(|c| code_to_hex(*c)).collect();
        p.keys[0] = "09 01 00 00".into();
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

    const LC: Code = [1, 0, 0xF0, 0];
    const RC: Code = [1, 0, 0xF1, 0];

    /// Yazım günlüğünü özgün matris üstünde yeniden oynatır: sol tık hiçbir anda kaybolmamalı.
    fn left_click_never_lost(m: &FakeMouse, slot: u8, start: [Code; MATRIX_LEN]) -> bool {
        let mut cur = start;
        for (s, i, code) in m.0.borrow().key_writes.iter() {
            if *s == slot {
                cur[usize::from(*i)] = *code;
            }
            if !cur[..USER_KEYS].contains(&LC) {
                return false;
            }
        }
        true
    }

    #[test]
    fn left_click_move_writes_new_entry_first_and_never_overwrites_old_unverified() {
        // Yeni sol tık girişine (1) yazım düşer: eski sol tık (0) ASLA ezilmez.
        let m = FakeMouse::new();
        m.0.borrow_mut().key_drop = Some(1);
        let mut moved = defaults();
        moved[0] = RC;
        moved[1] = LC;
        let e = ap(&m, 0, &moved).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("doğrulanamadı")),
            "{e:?}"
        );
        // Yeni giriş denendi ve (okumaya güvenilmediğinden) geri alındı; eski sol tık (0) hiç ezilmedi.
        assert_eq!(m.0.borrow().key_writes, vec![(0, 1, LC), (0, 1, RC)]);
        assert_eq!(m.0.borrow().keys[0], default_matrix());
        // Normal yer değiştirme: önce yeni giriş, sonra eskisi; sol tık hiç kaybolmaz.
        let m = FakeMouse::new();
        ap(&m, 0, &moved).unwrap();
        let idx: Vec<u8> = m.0.borrow().key_writes.iter().map(|w| w.1).collect();
        assert_eq!(idx, vec![1, 0]);
        assert!(left_click_never_lost(&m, 0, default_matrix()));
    }

    #[test]
    fn rollback_restores_left_click_entry_first() {
        // Sol tık 1'de; 0 <-> 1 takası. İkinci yazımdan sonra kenar etki: doğrulama uyuşmaz.
        let m = FakeMouse::new();
        {
            let mut s = m.0.borrow_mut();
            s.keys[0][0] = RC;
            s.keys[0][1] = LC;
            s.key_collateral = true;
            s.key_collateral_after = 1;
        }
        let start = m.0.borrow().keys[0];
        let mut want = defaults();
        want[0] = LC;
        want[1] = RC;
        let e = ap(&m, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("doğrulanamadı")),
            "{e:?}"
        );
        let idx: Vec<u8> = m.0.borrow().key_writes.iter().map(|w| w.1).collect();
        // Aşama 1: yeni sol tık (0); aşama 2: 1; geri alma: sol tıkı geri kazanan (1) önce, sonra 0.
        assert_eq!(idx, vec![0, 1, 1, 0]);
        assert!(left_click_never_lost(&m, 0, start));
        assert_eq!(m.0.borrow().keys[0][..6], start[..6]);
    }

    /// N'inci SET'te verilen hatayı döndüren sarmalayıcı (sürücü açıldı / cihaz koptu).
    struct FailNthWrite {
        inner: FakeMouse,
        n: u32,
        seen: std::cell::Cell<u32>,
        err: fn() -> apex_hid::HidError,
    }

    impl MouseLink for FailNthWrite {
        fn query(
            &self,
            p: &apex_proto::Packet,
            mode: apex_proto::SafetyMode,
        ) -> Result<[u8; 64], apex_hid::HidError> {
            if mode == apex_proto::SafetyMode::Write {
                self.seen.set(self.seen.get() + 1);
                if self.seen.get() == self.n {
                    return Err((self.err)());
                }
            }
            self.inner.query(p, mode)
        }
    }

    #[test]
    fn driver_or_dead_during_rollback_stops_immediately_without_reads() {
        for (err, want_err) in [
            (
                (|| apex_hid::HidError::OriginalDriverRunning) as fn() -> apex_hid::HidError,
                MouseError::Driver,
            ),
            (
                || apex_hid::HidError::Timeout,
                MouseError::Dead(apex_hid::HidError::Timeout.to_string()),
            ),
        ] {
            let inner = FakeMouse::new();
            inner.0.borrow_mut().key_collateral = true;
            let l = FailNthWrite {
                inner,
                n: 2, // 1. yazım normal, 2. SET = geri alma
                seen: std::cell::Cell::new(0),
                err,
            };
            let mut want = defaults();
            want[3] = [1, 0, 0xF3, 0];
            let e = ap(&l, 0, &want).unwrap_err();
            assert_eq!(e, want_err);
            // Yalnızca yazma öncesi ve yazma sonrası iki 208 okuması: geri almadan sonra okuma yok.
            let reads = l
                .inner
                .0
                .borrow()
                .log
                .iter()
                .filter(|(c, _)| *c == 208)
                .count();
            assert_eq!(reads, 2);
        }
        // Yazma sırasında (ilk SET) kesilme de olduğu gibi iletilir.
        let l = FailNthWrite {
            inner: FakeMouse::new(),
            n: 1,
            seen: std::cell::Cell::new(0),
            err: || apex_hid::HidError::OriginalDriverRunning,
        };
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert_eq!(ap(&l, 0, &want), Err(MouseError::Driver));
    }

    /// İlk SET'ten sonraki ilk `stale` 208 okumasına boş (bayat) tampon döndüren sarmalayıcı.
    struct StaleAfterWrite {
        inner: FakeMouse,
        stale: std::cell::Cell<u32>,
        asleep: bool,
        written: std::cell::Cell<bool>,
    }

    impl MouseLink for StaleAfterWrite {
        fn query(
            &self,
            p: &apex_proto::Packet,
            mode: apex_proto::SafetyMode,
        ) -> Result<[u8; 64], apex_hid::HidError> {
            if mode == apex_proto::SafetyMode::Write {
                self.written.set(true);
            } else if p.cmd() == 208 && self.written.get() && self.stale.get() > 0 {
                self.stale.set(self.stale.get() - 1);
                if self.asleep {
                    return Err(apex_hid::HidError::NotReady);
                }
                return Ok([0u8; 64]);
            }
            self.inner.query(p, mode)
        }
    }

    fn stale_link(stale: u32, asleep: bool) -> StaleAfterWrite {
        StaleAfterWrite {
            inner: FakeMouse::new(),
            stale: std::cell::Cell::new(stale),
            asleep,
            written: std::cell::Cell::new(false),
        }
    }

    #[test]
    fn failed_readback_after_write_rolls_back_sent_entries() {
        let l = stale_link(1, false);
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        let e = ap(&l, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("geri okuma başarısız")
                && t.contains("geri yazıldı ve doğrulandı")),
            "{e:?}"
        );
        // Gönderilen giriş özgün değerine geri yazıldı.
        assert_eq!(
            l.inner.0.borrow().key_writes,
            vec![(0, 3, [1, 0, 0xF3, 0]), (0, 3, [1, 0, 0xF4, 0])]
        );
        assert_eq!(l.inner.0.borrow().keys[0], default_matrix());
        // Sol tık taşınırken aşama 2'nin okuması bozulursa: sol tık hiçbir anda kaybolmaz.
        // Aşama 1 okuması geçer; bayat okuma aşama 2'nin yazımıyla kurulur.
        let mut moved = defaults();
        moved[0] = RC;
        moved[1] = LC;
        struct Phase2Stale(StaleAfterWrite);
        impl MouseLink for Phase2Stale {
            fn query(
                &self,
                p: &apex_proto::Packet,
                mode: apex_proto::SafetyMode,
            ) -> Result<[u8; 64], apex_hid::HidError> {
                // 2. SET (aşama 2'nin ilk yazımı) görülünce bir okuma bayat olur.
                if mode == apex_proto::SafetyMode::Write
                    && self.0.inner.0.borrow().key_writes.len() == 1
                {
                    self.0.stale.set(1);
                }
                self.0.query(p, mode)
            }
        }
        let l = Phase2Stale(stale_link(0, false));
        let e = ap(&l, 0, &moved).unwrap_err();
        assert!(matches!(&e, MouseError::Failed(t) if t.contains("geri okuma başarısız")));
        assert!(left_click_never_lost(&l.0.inner, 0, default_matrix()));
        assert_eq!(l.0.inner.0.borrow().keys[0], default_matrix());
    }

    #[test]
    fn asleep_readback_after_write_is_reported_as_asleep_without_rollback() {
        let l = stale_link(1, true);
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert_eq!(ap(&l, 0, &want), Err(MouseError::Asleep));
        assert_eq!(l.inner.0.borrow().key_writes, vec![(0, 3, [1, 0, 0xF3, 0])]);
    }

    #[test]
    fn matrix_without_left_click_before_write_is_not_touched() {
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0][0] = RC; // matriste sol tık yok
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        let e = ap(&m, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("sol tık yok")),
            "{e:?}"
        );
        assert!(
            m.0.borrow().key_writes.is_empty(),
            "yazma da geri alma da yok"
        );
        // Yabancı tampon (röle durumu gibi) 208 cevabı sayılmaz, hiçbir şey yazılmaz.
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0] = {
            let mut k = [[0u8; 4]; 16];
            k[0] = [1, 0, 0x5B, 1];
            k[1] = [0, 1, 2, 0];
            k
        };
        assert!(ap(&m, 0, &want).is_err());
        assert!(m.0.borrow().key_writes.is_empty());
    }

    #[test]
    fn original_matrix_is_handed_to_observer_before_first_write() {
        let m = FakeMouse::new();
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        let mut seen: Vec<(u8, [u8; 64], usize)> = Vec::new();
        let r = apply_keys(
            &m,
            1,
            &want,
            Z,
            &mut |s, raw| {
                seen.push((s, *raw, m.0.borrow().key_writes.len()));
                Ok(())
            },
            KeyMode::Apply,
        );
        assert!(r.is_ok());
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].0, seen[0].2), (1, 0), "yazımdan önce, yuva 1");
        assert_eq!(
            &seen[0].1[12..16],
            &[1, 0, 0xF4, 0],
            "özgün (değişmemiş) 3. giriş"
        );
        // Değişiklik yoksa gözlemci çağrılmaz.
        let mut n = 0;
        apply_keys(
            &m,
            1,
            &want,
            Z,
            &mut |_, _| {
                n += 1;
                Ok(())
            },
            KeyMode::Apply,
        )
        .unwrap();
        assert_eq!(n, 0);
        // Gözlemci hata verirse tuşlara dokunulmaz.
        let m = FakeMouse::new();
        let e = apply_keys(
            &m,
            0,
            &want,
            Z,
            &mut |_, _| Err(MouseError::Failed("yedek yazılamadı".into())),
            KeyMode::Apply,
        )
        .unwrap_err();
        assert_eq!(e, MouseError::Failed("yedek yazılamadı".into()));
        assert!(m.sets().is_empty());
    }

    #[test]
    fn rollback_stops_when_left_click_restore_is_not_verified() {
        // Sol tık 1'de; 0 <-> 1 takası. İkinci yazımda kenar etki (geri alma tetiklenir); geri
        // almanın ilk adımı (1 <- sol tık) düşer: kalan girişe (0 <- sağ tık) DOKUNULMAMALI.
        let m = FakeMouse::new();
        {
            let mut s = m.0.borrow_mut();
            s.keys[0][0] = RC;
            s.keys[0][1] = LC;
            s.key_collateral = true;
            s.key_collateral_after = 1;
            s.key_drop = Some(1);
            s.key_drop_after = 2;
        }
        let start = m.0.borrow().keys[0];
        let mut want = defaults();
        want[0] = LC;
        want[1] = RC;
        let e = ap(&m, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("kalan girişlere dokunulmadı")),
            "{e:?}"
        );
        let idx: Vec<u8> = m.0.borrow().key_writes.iter().map(|w| w.1).collect();
        assert_eq!(idx, vec![0, 1, 1], "geri almada 0. girişe yazılmadı");
        // Sol tık hâlâ matriste (0. girişte).
        assert!(m.0.borrow().keys[0][..USER_KEYS].contains(&LC));
        assert!(left_click_never_lost(&m, 0, start));
    }

    #[test]
    fn rollback_set_comes_from_sent_entries_not_readback() {
        // Yazım hiç etkili olmaz (okuma özgünle aynı): yine de GÖNDERİLEN giriş özgün değerine
        // geri yazılır; geri alınacak küme okumadan değil gönderilenlerden türer.
        let m = FakeMouse::new();
        m.0.borrow_mut().ignore_writes = true;
        let mut want = defaults();
        want[3] = [1, 0, 0xF3, 0];
        assert!(ap(&m, 0, &want).is_err());
        assert_eq!(
            m.0.borrow().key_writes,
            vec![(0, 3, [1, 0, 0xF3, 0]), (0, 3, [1, 0, 0xF4, 0])]
        );
    }

    #[test]
    fn unsupported_codes_are_refused_before_io_except_when_restoring_known_kinds() {
        let macro_code = [9u8, 1, 0, 0];
        let mut want = defaults();
        want[0] = RC;
        want[1] = LC;
        want[2] = macro_code;
        let m = FakeMouse::new();
        let e = ap(&m, 0, &want).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(t) if t.contains("Desteklenmeyen")),
            "{e:?}"
        );
        assert_eq!(m.calls(), 0);
        // Tanınmayan tür geri yüklemede de reddedilir.
        let mut junk = want;
        junk[2] = [7, 0, 0, 0];
        let e = apply_keys(&m, 0, &junk, Z, &mut |_, _| Ok(()), KeyMode::Restore).unwrap_err();
        assert!(matches!(e, MouseError::Failed(_)));
        assert_eq!(m.calls(), 0);
        // Yedekteki özgün makro girişi geri yüklenebilir.
        apply_keys(&m, 0, &want, Z, &mut |_, _| Ok(()), KeyMode::Restore).unwrap();
        assert_eq!(m.0.borrow().keys[0][2], macro_code);
    }

    #[test]
    fn original_mode_accepts_known_kinds_but_keeps_left_click_guard() {
        let macro_code = [9u8, 1, 0, 0];
        let mut orig = defaults();
        orig[2] = macro_code;
        // Matriste sol tık var: makroyu içeren özgün matrise dönüş yazılır.
        let m = FakeMouse::new();
        apply_keys(&m, 0, &orig, Z, &mut |_, _| Ok(()), KeyMode::Original).unwrap();
        assert_eq!(m.0.borrow().keys[0][2], macro_code);
        // Matriste sol tık yoksa (geçerli matris olsa da) yazılmaz.
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0][0] = RC;
        m.0.borrow_mut().keys[0][1] = [0; 4];
        assert!(apply_keys(&m, 0, &orig, Z, &mut |_, _| Ok(()), KeyMode::Original).is_err());
        assert!(m.0.borrow().key_writes.is_empty());
    }

    #[test]
    fn restore_mode_may_write_when_matrix_has_no_left_click_new_left_click_first() {
        let m = FakeMouse::new();
        // Sol tık kayıp ama matris geçerli (0. giriş sağ tık).
        m.0.borrow_mut().keys[0][0] = RC;
        m.0.borrow_mut().keys[0][1] = [0; 4];
        let want = defaults();
        // Profil uygulamasında reddedilir ...
        assert!(ap(&m, 0, &want).is_err());
        assert!(m.0.borrow().key_writes.is_empty());
        // ... geri yüklemede önce sol tık girişi (0), doğrulandıktan sonra gerisi yazılır.
        apply_keys(&m, 0, &want, Z, &mut |_, _| Ok(()), KeyMode::Restore).unwrap();
        let idx: Vec<u8> = m.0.borrow().key_writes.iter().map(|w| w.1).collect();
        assert_eq!(idx, vec![0, 1]);
        assert_eq!(m.0.borrow().keys[0], default_matrix());
        // Geçersiz (bayat) matriste geri yükleme de yazmaz.
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[0] = [[0; 4]; 16];
        assert!(apply_keys(&m, 0, &want, Z, &mut |_, _| Ok(()), KeyMode::Restore).is_err());
        assert!(m.0.borrow().key_writes.is_empty());
    }
}
