//! Pil eşiği uyarıcısı: her eşik için bir kez bildirir, şarjla yeniden kurulur.

/// Yeniden kurma payı: pil `eşik + 5` ve üstüne çıkınca eşik tekrar kurulur.
const REARM_MARGIN: u8 = 5;

pub struct BatteryAlerter {
    /// (eşik, kurulu mu) — eşikler azalan sırada.
    levels: Vec<(u8, bool)>,
}

impl BatteryAlerter {
    pub fn new(thresholds: &[u8]) -> Self {
        let mut t: Vec<u8> = thresholds.to_vec();
        t.sort_unstable_by(|a, b| b.cmp(a));
        t.dedup();
        Self {
            levels: t.into_iter().map(|t| (t, true)).collect(),
        }
    }

    /// Yeni pil yüzdesini işler; bildirilecek eşiği (varsa en düşüğünü) döndürür.
    pub fn update(&mut self, pct: u8) -> Option<u8> {
        let mut fired = None;
        for (t, armed) in self.levels.iter_mut() {
            if !*armed && pct >= t.saturating_add(REARM_MARGIN) {
                *armed = true;
            }
            if *armed && pct <= *t {
                *armed = false;
                fired = Some(*t); // azalan sırada: sonuncu en düşük eşik
            }
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fires_each_threshold_once() {
        let mut b = BatteryAlerter::new(&[20, 10]);
        assert_eq!(b.update(25), None);
        assert_eq!(b.update(20), Some(20));
        assert_eq!(b.update(19), None);
        assert_eq!(b.update(10), Some(10));
        assert_eq!(b.update(9), None);
    }

    #[test]
    fn jump_over_two_fires_lowest_only() {
        let mut b = BatteryAlerter::new(&[20, 10]);
        assert_eq!(b.update(30), None);
        assert_eq!(b.update(8), Some(10));
        assert_eq!(b.update(7), None);
    }

    #[test]
    fn rearms_after_charge() {
        let mut b = BatteryAlerter::new(&[20, 10]);
        assert_eq!(b.update(8), Some(10));
        assert_eq!(b.update(15), None); // 10 yeniden kuruldu
        assert_eq!(b.update(9), Some(10));
        assert_eq!(b.update(25), None); // 20 de kuruldu
        assert_eq!(b.update(20), Some(20));
    }

    #[test]
    fn noise_does_not_refire() {
        let mut b = BatteryAlerter::new(&[20, 10]);
        let n = [20, 21, 20, 21].iter().filter_map(|&p| b.update(p)).count();
        assert_eq!(n, 1);
    }

    #[test]
    fn startup_below_threshold_fires_once() {
        let mut b = BatteryAlerter::new(&[20, 10]);
        assert_eq!(b.update(15), Some(20));
        assert_eq!(b.update(15), None);
    }
}
