//! Stand ekranı yıpranma ve saat eşitleme kuralları (saf): sayılar faz planının "Güvenlik
//! kararı" bölümünden.

use serde::{Deserialize, Serialize};
use std::time::Instant;

/// İki otomatik yazma arasının alt sınırı.
pub const MIN_AUTO_MINUTES: u32 = 30;
/// Günde en çok otomatik yazma.
pub const AUTO_DAILY_CAP: u32 = 24;
/// Gün içinde (elle + otomatik) bu kadar yazmadan sonra her gönderim onay ister.
pub const CONFIRM_ABOVE: u32 = 50;
const MANUAL_COOLDOWN_S: u64 = 10;
const CLOCK_MIN_S: u64 = 60;
const CLOCK_EVERY_S: u64 = 86_400;
const CLOCK_JUMP_MS: u64 = 2_000;
/// Özet yuvaları: 5 katman + GIF.
pub const SLOTS: usize = 6;
pub const GIF_SLOT: usize = 5;

/// Diskteki yazma sayacı (`screen/log.json`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct WriteLog {
    /// Son yazma denemesi (Unix saniyesi, 0 = hiç).
    pub last_unix: u64,
    /// Sayaçların ait olduğu yerel gün (`yyyymmdd`).
    pub day: u32,
    /// O gün elle + otomatik yazma.
    pub count_today: u32,
    pub auto_today: u32,
    /// Ömür boyu yazma.
    pub total: u32,
    /// Yuva başına başarıyla gönderilen son içeriğin özeti (0 = bilinmiyor).
    pub hashes: [u64; SLOTS],
}

impl WriteLog {
    /// (elle + otomatik, otomatik) o günkü yazma sayıları.
    pub fn writes_on(&self, day: u32) -> (u32, u32) {
        if self.day == day {
            (self.count_today, self.auto_today)
        } else {
            (0, 0)
        }
    }

    /// Gönderim onay istiyorsa o günkü yazma sayısı.
    pub fn needs_confirm(&self, day: u32) -> Option<u32> {
        let (all, _) = self.writes_on(day);
        (all >= CONFIRM_ABOVE).then_some(all)
    }

    /// Yazmadan ÖNCE çağrılır: sayaçlar artar, üzerine yazılacak yuvanın özeti unutulur.
    pub fn record(&mut self, now_unix: u64, day: u32, auto: bool, slot: usize) {
        let (all, autos) = self.writes_on(day);
        self.day = day;
        self.count_today = all.saturating_add(1);
        self.auto_today = autos.saturating_add(u32::from(auto));
        self.total = self.total.saturating_add(1);
        self.last_unix = now_unix;
        self.hashes[slot] = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Send,
    Unchanged,
    /// Bu kadar saniye sonra.
    Wait(u64),
    CapReached,
}

/// İçerikten bağımsız kısım (görüntüyü çizmeden önce sorulur): günlük sınır ve en kısa aralık.
pub fn auto_gate(log: &WriteLog, now_unix: u64, day: u32, min_minutes: u32) -> Verdict {
    if log.writes_on(day).1 >= AUTO_DAILY_CAP || log.needs_confirm(day).is_some() {
        return Verdict::CapReached;
    }
    let need = u64::from(min_minutes.max(MIN_AUTO_MINUTES)) * 60;
    // Geri alınan saat de aralık sayılır (günlük sınır yine geçerli).
    let elapsed = now_unix.abs_diff(log.last_unix);
    if elapsed < need {
        Verdict::Wait(need - elapsed)
    } else {
        Verdict::Send
    }
}

pub fn auto_verdict(
    log: &WriteLog,
    slot: usize,
    hash: u64,
    now_unix: u64,
    day: u32,
    min_minutes: u32,
) -> Verdict {
    if log.hashes[slot] == hash {
        return Verdict::Unchanged;
    }
    auto_gate(log, now_unix, day, min_minutes)
}

/// Elle gönderim koruması; `Err` kalan saniye. Son yazma ileride görünüyorsa (saat geri
/// alınmış) tam bekleme uygulanır.
pub fn manual_verdict(log: &WriteLog, now_unix: u64) -> Result<(), u64> {
    match now_unix.checked_sub(log.last_unix) {
        Some(e) if e < MANUAL_COOLDOWN_S => Err(MANUAL_COOLDOWN_S - e),
        None => Err(MANUAL_COOLDOWN_S),
        _ => Ok(()),
    }
}

/// Saat şimdi gönderilsin mi: en sık dakikada bir; `requested` (bağlanma, atlama) ya da günde bir.
pub fn clock_due(since_last_s: Option<u64>, requested: bool) -> bool {
    match since_last_s {
        None => true,
        Some(s) => s >= CLOCK_MIN_S && (requested || s >= CLOCK_EVERY_S),
    }
}

/// Sistem saati, geçen gerçek süreden 2 saniyeden çok saptı mı.
pub fn clock_jumped(wall_delta_ms: i64, mono_delta_ms: i64) -> bool {
    wall_delta_ms.abs_diff(mono_delta_ms) > CLOCK_JUMP_MS
}

/// Saat eşitleme zamanlaması (hub her turda besler).
#[derive(Default)]
pub struct ClockCtl {
    last: Option<Instant>,
    requested: bool,
    seen: Option<(Instant, i64)>,
}

impl ClockCtl {
    /// Alıcıya bağlanıldı.
    pub fn request(&mut self) {
        self.requested = true;
    }

    /// Yerel saati (ms) gerçek süreyle karşılaştırır; atlama varsa eşitleme ister.
    pub fn watch(&mut self, now: Instant, local_ms: i64) {
        if let Some((then, ms)) = self.seen.replace((now, local_ms)) {
            let mono = now.saturating_duration_since(then).as_millis() as i64;
            self.requested |= clock_jumped(local_ms - ms, mono);
        }
    }

    fn since(&self, now: Instant) -> Option<u64> {
        self.last
            .map(|l| now.saturating_duration_since(l).as_secs())
    }

    fn sent(&mut self, now: Instant) {
        self.last = Some(now);
        self.requested = false;
    }

    /// Kendiliğinden eşitleme zamanı geldiyse `true` (gönderilmiş sayar).
    pub fn take_due(&mut self, now: Instant) -> bool {
        let due = clock_due(self.since(now), self.requested);
        if due {
            self.sent(now);
        }
        due
    }

    /// "Saati eşitle" komutu; `Err` kalan saniye.
    pub fn manual(&mut self, now: Instant) -> Result<(), u64> {
        match self.since(now) {
            Some(s) if s < CLOCK_MIN_S => Err(CLOCK_MIN_S - s),
            _ => {
                self.sent(now);
                Ok(())
            }
        }
    }
}

/// Otomatik panoda pil %10 adımla çizilir.
pub fn battery_step(pct: u8) -> u8 {
    pct / 10 * 10
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u32 = 20261214;
    const T: u64 = 1_800_000_000;

    fn written(now: u64, auto: bool) -> WriteLog {
        let mut log = WriteLog::default();
        log.record(now, DAY, auto, 0);
        log.hashes[0] = 7;
        log
    }

    #[test]
    fn auto_unchanged_never_sends() {
        let log = written(T, true);
        for later in [0, 3600, 86_400 * 30] {
            assert_eq!(
                auto_verdict(&log, 0, 7, T + later, DAY, 30),
                Verdict::Unchanged
            );
        }
        // Başka katmanın özeti ayrıdır.
        assert_eq!(auto_verdict(&log, 1, 7, T + 1800, DAY, 30), Verdict::Send);
    }

    #[test]
    fn auto_respects_min_interval() {
        let log = written(T, true);
        assert_eq!(
            auto_verdict(&log, 0, 8, T + 100, DAY, 30),
            Verdict::Wait(1700)
        );
        assert_eq!(auto_verdict(&log, 0, 8, T + 1800, DAY, 30), Verdict::Send);
        // 30 dakikanın altı istenemez.
        assert_eq!(
            auto_verdict(&log, 0, 8, T + 60, DAY, 1),
            Verdict::Wait(1740)
        );
        assert_eq!(
            auto_verdict(&log, 0, 8, T + 1800, DAY, 60),
            Verdict::Wait(1800)
        );
        // Saat geri alınmışsa da aralık kadar uzaklaşmadan yazılmaz.
        assert_eq!(
            auto_verdict(&log, 0, 8, T - 100, DAY, 30),
            Verdict::Wait(1700)
        );
    }

    #[test]
    fn daily_cap() {
        let mut log = WriteLog::default();
        for i in 0..24 {
            let now = T + i * 1800;
            assert_eq!(auto_gate(&log, now, DAY, 30), Verdict::Send);
            log.record(now, DAY, true, 0);
        }
        assert_eq!(auto_gate(&log, T + 24 * 1800, DAY, 30), Verdict::CapReached);
        assert_eq!(log.writes_on(DAY), (24, 24));
        assert_eq!(log.total, 24);
        // Elle gönderim 50'ye kadar onaysız; sonrasında her seferinde onay, otomatik de durur.
        for _ in 24..50 {
            assert_eq!(log.needs_confirm(DAY), None);
            log.record(T, DAY, false, 1);
        }
        assert_eq!(log.needs_confirm(DAY), Some(50));
        let mut manual = WriteLog::default();
        for _ in 0..50 {
            manual.record(T, DAY, false, 1);
        }
        assert_eq!(auto_gate(&manual, T + 3600, DAY, 30), Verdict::CapReached);
    }

    #[test]
    fn day_rollover_resets() {
        let mut log = WriteLog::default();
        for _ in 0..60 {
            log.record(T, DAY, true, 0);
        }
        assert_eq!(log.writes_on(DAY + 1), (0, 0));
        assert_eq!(log.needs_confirm(DAY + 1), None);
        assert_eq!(auto_gate(&log, T + 86_400, DAY + 1, 30), Verdict::Send);
        log.record(T + 86_400, DAY + 1, false, 0);
        assert_eq!(log.writes_on(DAY + 1), (1, 0));
        assert_eq!(log.total, 61);
    }

    #[test]
    fn manual_cooldown() {
        assert_eq!(manual_verdict(&WriteLog::default(), T), Ok(()));
        let log = written(T, false);
        assert_eq!(manual_verdict(&log, T), Err(10));
        assert_eq!(manual_verdict(&log, T + 4), Err(6));
        assert_eq!(manual_verdict(&log, T + 10), Ok(()));
        assert_eq!(manual_verdict(&log, T - 3600), Err(10));
    }

    #[test]
    fn record_forgets_the_overwritten_content() {
        let mut log = written(T, false);
        log.hashes[1] = 9;
        log.record(T, DAY, false, 0);
        assert_eq!(log.hashes[0], 0);
        assert_eq!(log.hashes[1], 9);
    }

    #[test]
    fn clock_schedule() {
        // Bağlanınca: hiç eşitlenmedi.
        assert!(clock_due(None, false));
        assert!(!clock_due(Some(59), true));
        assert!(clock_due(Some(60), true));
        assert!(!clock_due(Some(3600), false));
        assert!(clock_due(Some(86_400), false));
        assert!(!clock_jumped(10_000, 10_000));
        assert!(!clock_jumped(12_000, 10_000));
        assert!(clock_jumped(12_001, 10_000));
        assert!(clock_jumped(-3_600_000, 10_000));
    }

    #[test]
    fn clock_ctl_connect_daily_and_jump() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + std::time::Duration::from_secs(s);
        let mut c = ClockCtl::default();
        c.watch(at(0), 0);
        assert!(c.take_due(at(0)));
        c.watch(at(10), 10_000);
        assert!(!c.take_due(at(10)));
        assert_eq!(c.manual(at(20)), Err(40));
        // Saat bir saat ileri atladı: dakika dolunca gönderilir.
        c.watch(at(30), 3_630_000);
        assert!(!c.take_due(at(30)));
        assert!(c.take_due(at(60)));
        assert!(!c.take_due(at(200)));
        assert!(c.take_due(at(60 + 86_400)));
    }

    #[test]
    fn auto_battery_moves_in_tens() {
        assert_eq!(battery_step(87), 80);
        assert_eq!(battery_step(80), 80);
        assert_eq!(battery_step(100), 100);
        assert_eq!(battery_step(9), 0);
    }
}
