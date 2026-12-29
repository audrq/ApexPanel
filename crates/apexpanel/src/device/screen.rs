//! Stand ekranına yükleme ve saat eşitleme. Ekran paketleri alıcının KENDİSİNE gider (röle yok);
//! kablolu farede ekran yoktur. 37 ve 165 yalnızca `upload`dan, 40 yalnızca `set_clock`tan, 172 yalnızca `erase`den
//! çıkar.
//!
//! İşçi alıcıya bağlıyken: `DongleScreen::new(link)` ile ekranı alır. `upload` uzun sürer
//! (tam ekran ~600 paket) ve çağıranın iş parçacığında koşar; `abort` alıcının çıkarılmasını ve
//! programdan çıkışı bildirmelidir (orijinal sürücü ayrıca her 64 pakette denetlenir).

use super::mouse::MouseLink;
use apex_hid::{guard, HidError, Transport};
use apex_proto::screen::{
    clock_packet, content_rect, data_packets, encode_pixels, erase_ok, erase_packet,
    prepare_packet, prepare_ready, ClockTime, FrameHeader, Rect, CHUNK, CHUNK_END_US,
    CHUNK_SPIN_US, CHUNK_START_US, LAYERS, MAX_FRAMES, SCREEN_H, SCREEN_W,
};
use apex_proto::{Packet, SafetyMode};
use std::fmt;
use std::time::{Duration, Instant};

const RGB_LEN: usize = SCREEN_W as usize * SCREEN_H as usize * 3;
const READY_TRIES: u32 = 3;
const READY_INTERVAL: Duration = Duration::from_millis(100);
/// 165'i gönderip cevabını okumadan önceki bekleme (orijinaldeki gibi).
const PREPARE_DELAY: Duration = Duration::from_millis(100);
/// 172 (silme) cevabını okumadan önceki bekleme.
const ERASE_DELAY: Duration = Duration::from_millis(150);
const AFTER_UPLOAD: Duration = Duration::from_millis(500);
/// İptal ve sürücü denetiminin paket aralığı (her karenin başında da yapılır).
const CHECK_EVERY: usize = 64;

/// Paket temposu için monotonik zaman kaynağı; testlerde sahte saatle değiştirilir.
trait UploadPacing {
    /// Başlangıçtan bu yana geçen mikrosaniye.
    fn now_us(&self) -> u64;
    /// Hedef ana kadar bekler (uyur, son 300 µs'yi spin_loop ile geçirir).
    fn wait_until_us(&self, target_us: u64);
}

struct RealPacing {
    start: Instant,
}

impl RealPacing {
    fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl UploadPacing for RealPacing {
    fn now_us(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn wait_until_us(&self, target_us: u64) {
        loop {
            let now = self.now_us();
            if now >= target_us {
                break;
            }
            let remaining = target_us - now;
            if remaining > CHUNK_SPIN_US {
                std::thread::sleep(Duration::from_micros(remaining));
            } else {
                while self.now_us() < target_us {
                    std::hint::spin_loop();
                }
                break;
            }
        }
    }
}

/// Sonraki 37 paketinin hedef başlangıcı (µs): önceki başlangıç + 3000 ile önceki bitiş +
/// 2000'in büyüğü. Geride kalınan süre sonraki hedefe taşınmaz (telafi yok).
fn next_packet_target_us(prev_start_us: u64, prev_end_us: u64) -> u64 {
    (prev_start_us + CHUNK_START_US).max(prev_end_us + CHUNK_END_US)
}

fn wait_us(target_us: u64, now_us: u64) -> u64 {
    target_us.saturating_sub(now_us)
}

#[cfg(windows)]
struct YuksekCozunurluk;

#[cfg(windows)]
impl YuksekCozunurluk {
    fn basla() -> Self {
        use windows_sys::Win32::Media::timeBeginPeriod;
        // SAFETY: yalnızca süreç zamanlayıcı çözünürlüğünü 1 ms'ye çeker.
        let _ = unsafe { timeBeginPeriod(1) };
        YuksekCozunurluk
    }
}

#[cfg(windows)]
impl Drop for YuksekCozunurluk {
    fn drop(&mut self) {
        use windows_sys::Win32::Media::timeEndPeriod;
        // SAFETY: `basla`daki çağrının karşılığı.
        let _ = unsafe { timeEndPeriod(1) };
    }
}

#[cfg(not(windows))]
struct YuksekCozunurluk;

#[cfg(not(windows))]
impl YuksekCozunurluk {
    fn basla() -> Self {
        YuksekCozunurluk
    }
}

pub trait ScreenLink {
    /// 165 gönderir ve cevabını okur.
    fn prepare(&self, p: &Packet) -> Result<[u8; 64], HidError>;
    /// 37 ya da 40 gönderir; cevap okunmaz.
    fn data(&self, p: &Packet) -> Result<(), HidError>;
    /// 44 gönderir ve cevabını okur.
    fn erase(&self, p: &Packet) -> Result<[u8; 64], HidError>;
    /// Orijinal sürücünün TAZE denetimi.
    fn driver_running(&self) -> bool;
}

/// Gerçek bağlantı: alıcının taşıyıcısı.
pub struct DongleScreen<'a> {
    transport: &'a Transport,
}

impl<'a> DongleScreen<'a> {
    /// Alıcı olmayan bağlantıda `NotDongle`.
    pub fn new(link: &'a dyn MouseLink) -> Result<Self, UploadError> {
        link.screen_transport()
            .map(|transport| DongleScreen { transport })
            .ok_or(UploadError::NotDongle)
    }
}

impl ScreenLink for DongleScreen<'_> {
    fn prepare(&self, p: &Packet) -> Result<[u8; 64], HidError> {
        self.transport.exchange(p, SafetyMode::Write, PREPARE_DELAY)
    }

    fn data(&self, p: &Packet) -> Result<(), HidError> {
        self.transport.send_only(p, SafetyMode::Write)
    }

    fn erase(&self, p: &Packet) -> Result<[u8; 64], HidError> {
        self.transport
            .erase_screen(p, SafetyMode::Write, ERASE_DELAY)
    }

    fn driver_running(&self) -> bool {
        guard::original_driver_running()
    }
}

/// Bir kare: 128*128*3 RGB.
pub struct Frame {
    pub rgb: Vec<u8>,
    pub delay_ms: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    NotDongle,
    NotReady,
    DriverRunning,
    Aborted,
    Device(String),
    Invalid(String),
}

impl fmt::Display for UploadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UploadError::NotDongle => crate::i18n::pick(
                "Dock screen can only be updated via the wireless receiver (dock)",
                "仅通过无线接收底座连接时才可更新底座屏幕",
                "Stand ekranına yalnızca alıcı (stand) üzerinden gönderilebilir",
            ),
            UploadError::NotReady => crate::i18n::pick(
                "Dock screen was not ready; please try again shortly",
                "底座屏幕未就绪，请稍后再试",
                "Stand ekranı hazır olmadı; biraz sonra yeniden deneyin",
            ),
            UploadError::DriverRunning => crate::i18n::pick(
                "Official AJAZZ driver is open",
                "黑爵官方驱动已打开",
                "Orijinal AJAZZ sürücüsü açık",
            ),
            UploadError::Aborted => crate::i18n::pick(
                "Upload aborted",
                "上传已中止",
                "Yükleme durduruldu",
            ),
            UploadError::Device(m) | UploadError::Invalid(m) => m,
        })
    }
}

impl std::error::Error for UploadError {}

impl From<HidError> for UploadError {
    fn from(e: HidError) -> Self {
        match e {
            HidError::OriginalDriverRunning => UploadError::DriverRunning,
            e => UploadError::Device(e.to_string()),
        }
    }
}

fn invalid(e: impl fmt::Display) -> UploadError {
    UploadError::Invalid(e.to_string())
}

fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// Tek karede `layer` katmanına (0..=4), çok karede GIF olarak yükler (`layer` kullanılmaz).
/// `abort` 165'ten önce, her karede, her 64 pakette ve bitişte sorulur; `progress` yüzde alır,
/// 100 yalnızca başarıda. Hata halinde kalan paketler gönderilmez, yükleme sürdürülmez.
/// Paketler arasında başlangıçlar 3000 µs, bitişten sonra en az 2000 µs hedeflenir.
pub fn upload(
    link: &dyn ScreenLink,
    layer: u8,
    frames: &[Frame],
    abort: &dyn Fn() -> Option<UploadError>,
    pause: &dyn Fn(Duration),
    progress: &mut dyn FnMut(u8),
) -> Result<(), UploadError> {
    let _yuksek = YuksekCozunurluk::basla();
    upload_with(
        link,
        layer,
        frames,
        abort,
        pause,
        progress,
        &RealPacing::new(),
    )
}

fn upload_with(
    link: &dyn ScreenLink,
    layer: u8,
    frames: &[Frame],
    abort: &dyn Fn() -> Option<UploadError>,
    pause: &dyn Fn(Duration),
    progress: &mut dyn FnMut(u8),
    pacing: &dyn UploadPacing,
) -> Result<(), UploadError> {
    let count = match u8::try_from(frames.len()) {
        Ok(n) if (1..=MAX_FRAMES).contains(&n) => n,
        _ => {
            return Err(invalid(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Frame count must be 1-{MAX_FRAMES}"),
                crate::i18n::Locale::ZhCn => format!("帧数必须在 1–{MAX_FRAMES} 之间"),
                crate::i18n::Locale::Tr => format!("Kare sayısı 1-{MAX_FRAMES} olmalı"),
            }))
        }
    };
    if count == 1 && layer >= LAYERS {
        return Err(invalid(crate::i18n::pick(
            "Invalid screen slot",
            "无效的屏幕槽位",
            "Geçersiz ekran katmanı",
        )));
    }
    if frames.iter().any(|f| f.rgb.len() != RGB_LEN) {
        return Err(invalid(crate::i18n::pick(
            "Image must be 128×128",
            "图像尺寸必须为 128×128",
            "Görüntü 128×128 olmalı",
        )));
    }
    let rect = frames
        .iter()
        .map(|f| content_rect(&f.rgb))
        .reduce(union)
        .unwrap_or(Rect::FULL);
    let header = |i: u8| FrameHeader {
        index: if count == 1 { layer } else { i },
        count,
        // Tek karede gecikme anlamsız; güvenlik süzgeci 0 ister.
        delay_ms: if count == 1 {
            0
        } else {
            frames[usize::from(i)].delay_ms
        },
        rect,
    };
    let check = || match abort() {
        Some(e) => Err(e),
        None if link.driver_running() => Err(UploadError::DriverRunning),
        None => Ok(()),
    };

    let prepare = prepare_packet(&header(0)).map_err(invalid)?;
    let mut tries = 0;
    loop {
        check()?;
        if prepare_ready(&link.prepare(&prepare)?) {
            break;
        }
        tries += 1;
        if tries == READY_TRIES {
            return Err(UploadError::NotReady);
        }
        pause(READY_INTERVAL);
    }
    pause(READY_INTERVAL);

    let (mut sent, mut shown) = (0, 0);
    let mut previous: Option<(u64, u64)> = None;
    for (i, frame) in (0..count).zip(frames) {
        let data = encode_pixels(&frame.rgb, rect);
        let total = usize::from(count) * data.len().div_ceil(CHUNK);
        let packets = data_packets(&header(i), &data).map_err(invalid)?;
        for (n, p) in packets.iter().enumerate() {
            if n % CHECK_EVERY == 0 {
                check()?;
            }
            if let Some((prev_start, prev_end)) = previous {
                let target = next_packet_target_us(prev_start, prev_end);
                if wait_us(target, pacing.now_us()) > 0 {
                    pacing.wait_until_us(target);
                }
            }
            let start_us = pacing.now_us();
            link.data(p)?;
            let end_us = pacing.now_us();
            previous = Some((start_us, end_us));
            sent += 1;
            let percent = (sent * 100 / total).min(99) as u8;
            if percent > shown {
                shown = percent;
                progress(percent);
            }
        }
    }
    pause(AFTER_UPLOAD);
    check()?;
    progress(100);
    Ok(())
}

/// Standdaki TÜM resim ve GIF'leri siler (geri alınamaz). Aygıt silmeyi yaklaşık 55 sn
/// sürdürür; bu süre boyunca beklemek çağıranın işidir.
pub fn erase(link: &dyn ScreenLink) -> Result<(), UploadError> {
    if link.driver_running() {
        return Err(UploadError::DriverRunning);
    }
    if erase_ok(&link.erase(&erase_packet())?) {
        Ok(())
    } else {
        Err(invalid("Stand silme komutunu onaylamadı"))
    }
}

/// Standın saatini ayarlar; `t` sistem saatinden gelmelidir.
pub fn set_clock(link: &dyn ScreenLink, t: &ClockTime) -> Result<(), UploadError> {
    let p = clock_packet(t).map_err(invalid)?;
    if link.driver_running() {
        return Err(UploadError::DriverRunning);
    }
    link.data(&p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::mouse::fake::FakeMouse;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Default)]
    struct Fake {
        /// Gönderilen her paket, sırayla.
        sent: RefCell<Vec<Packet>>,
        /// Kaçıncı 165'te hazır (1 tabanlı); 0 = hiç.
        ready_at: usize,
        /// Bu kadar paket gittikten sonra orijinal sürücü "açılır".
        driver_after: Cell<Option<usize>>,
        /// Bu kadar paketten sonra gönderim hata verir (alıcı çıkarıldı).
        fail_after: Cell<Option<usize>>,
        /// Silme cevabı onaylasın mı.
        erase_ok: bool,
        /// Sahte saat (testte ilerletilir).
        clock: RefCell<Option<Rc<Cell<u64>>>>,
        /// Her 37 paketinin gönderimi bu kadar µs sürer.
        send_us: Cell<u64>,
        /// 37 paketlerinin (başlangıç, bitiş) anları.
        times: RefCell<Vec<(u64, u64)>>,
    }

    impl Fake {
        fn ready() -> Fake {
            Fake {
                ready_at: 1,
                ..Default::default()
            }
        }
        fn count(&self, cmd: u8) -> usize {
            self.sent.borrow().iter().filter(|p| p.cmd() == cmd).count()
        }
    }

    impl ScreenLink for Fake {
        fn prepare(&self, p: &Packet) -> Result<[u8; 64], HidError> {
            self.sent.borrow_mut().push(*p);
            let mut r = [0u8; 64];
            r[0] = p.cmd();
            r[1] = u8::from(self.ready_at != 0 && self.count(165) >= self.ready_at);
            Ok(r)
        }
        fn data(&self, p: &Packet) -> Result<(), HidError> {
            if self
                .fail_after
                .get()
                .is_some_and(|n| self.sent.borrow().len() >= n)
            {
                return Err(HidError::NotFound);
            }
            if let Some(clock) = self.clock.borrow().clone() {
                let start = clock.get();
                clock.set(start.saturating_add(self.send_us.get()));
                self.times.borrow_mut().push((start, clock.get()));
            }
            self.sent.borrow_mut().push(*p);
            Ok(())
        }
        fn erase(&self, p: &Packet) -> Result<[u8; 64], HidError> {
            self.sent.borrow_mut().push(*p);
            let mut r = [0u8; 64];
            if self.erase_ok {
                r[..5].copy_from_slice(&[172, 170, 170, 85, 85]);
            }
            Ok(r)
        }
        fn driver_running(&self) -> bool {
            self.driver_after
                .get()
                .is_some_and(|n| self.sent.borrow().len() >= n)
        }
    }

    /// `pixels`: (x, y) noktaları beyaz, gerisi siyah.
    fn frame(pixels: &[(usize, usize)], delay_ms: u8) -> Frame {
        let mut rgb = vec![0u8; 128 * 128 * 3];
        for &(x, y) in pixels {
            rgb[(y * 128 + x) * 3..][..3].fill(255);
        }
        Frame { rgb, delay_ms }
    }

    fn full_frame() -> Frame {
        Frame {
            rgb: vec![0x80; 128 * 128 * 3],
            delay_ms: 0,
        }
    }

    struct Run {
        result: Result<(), UploadError>,
        pauses: Vec<u64>,
        waits: Vec<u64>,
        progress: Vec<u8>,
    }

    struct FakePace {
        clock: Rc<Cell<u64>>,
        waits: RefCell<Vec<u64>>,
    }

    impl UploadPacing for FakePace {
        fn now_us(&self) -> u64 {
            self.clock.get()
        }

        fn wait_until_us(&self, target_us: u64) {
            let now = self.clock.get();
            let wait = target_us.saturating_sub(now);
            if wait > 0 {
                self.waits.borrow_mut().push(wait);
                self.clock.set(target_us);
            }
        }
    }

    fn run_with(
        link: &Fake,
        layer: u8,
        frames: &[Frame],
        abort: &dyn Fn() -> Option<UploadError>,
    ) -> Run {
        let clock = Rc::new(Cell::new(0u64));
        *link.clock.borrow_mut() = Some(clock.clone());
        link.times.borrow_mut().clear();
        let pace = FakePace {
            clock: clock.clone(),
            waits: RefCell::new(Vec::new()),
        };
        let pauses = RefCell::new(Vec::new());
        let mut progress = Vec::new();
        let result = upload_with(
            link,
            layer,
            frames,
            abort,
            &|d| {
                pauses.borrow_mut().push(d.as_millis() as u64);
                let add = u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
                clock.set(clock.get().saturating_add(add));
            },
            &mut |p| progress.push(p),
            &pace,
        );
        Run {
            result,
            pauses: pauses.into_inner(),
            waits: pace.waits.into_inner(),
            progress,
        }
    }

    fn run(link: &Fake, layer: u8, frames: &[Frame]) -> Run {
        run_with(link, layer, frames, &|| None)
    }

    #[test]
    fn uploads_prepare_once_then_chunks() {
        let link = Fake {
            ready_at: 3,
            ..Default::default()
        };
        let r = run(&link, 2, &[full_frame()]);
        assert_eq!(r.result, Ok(()));
        let sent = link.sent.borrow();
        assert_eq!(link.count(165), 3);
        assert_eq!(link.count(37), 586);
        assert!(sent[..3].iter().all(|p| p.cmd() == 165));
        assert_eq!(&sent[0].0[1..3], &[2, 1], "index=katman, count=1");
        assert_eq!(&sent[3].0[1..7], &[2, 1, 0, 0, 0, 56]);
        // Hazır olana kadar 100 ms, hazır olunca 100 ms, sonda 500 ms; paket arası
        // sabit uyku yok (hedefli tempo sahte saatle).
        assert_eq!(&r.pauses, &[100, 100, 100, 500]);
        assert_eq!(r.waits.len(), 585);
        assert!(r.waits.iter().all(|&w| w == CHUNK_START_US));
        assert_eq!(r.progress.last(), Some(&100));
        assert!(r.progress.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn pacing_keeps_start_and_end_gaps_with_fake_clock() {
        for send_us in [0u64, 500, 1_500, 2_000, 3_000, 5_000] {
            let link = Fake::ready();
            link.send_us.set(send_us);
            let r = run(&link, 0, &[full_frame()]);
            assert_eq!(r.result, Ok(()), "send_us={send_us}");
            let times = link.times.borrow();
            assert_eq!(times.len(), 586, "send_us={send_us}");
            for pair in times.windows(2) {
                let (start1, end1) = pair[0];
                let (start2, end2) = pair[1];
                assert!(end1 >= start1 && end2 >= start2);
                assert!(
                    start2 - start1 >= CHUNK_START_US,
                    "başlangıç aralığı {} < {} (send_us={send_us})",
                    start2 - start1,
                    CHUNK_START_US
                );
                assert!(
                    start2 - end1 >= CHUNK_END_US,
                    "bitiş sonrası {} < {} (send_us={send_us})",
                    start2 - end1,
                    CHUNK_END_US
                );
            }
        }
    }

    #[test]
    fn next_target_uses_start_and_end_without_catch_up() {
        assert_eq!(next_packet_target_us(1_000, 1_500), 4_000);
        assert_eq!(wait_us(4_000, 1_600), 2_400);
        // Gönderim uzunsa bitiş + en az bekleme baskın gelir.
        assert_eq!(next_packet_target_us(1_000, 2_500), 4_500);
        assert_eq!(wait_us(4_500, 2_600), 1_900);
        // Geç kalınca bekleme yok; sonraki hedef geç başlangıçtan kurulur.
        assert_eq!(wait_us(9_000, 10_000), 0);
        assert_eq!(next_packet_target_us(10_000, 10_400), 13_000);
    }

    #[test]
    fn gives_up_after_3_not_ready() {
        let link = Fake::default();
        let r = run(&link, 0, &[full_frame()]);
        assert_eq!(r.result, Err(UploadError::NotReady));
        assert_eq!(link.count(165), 3);
        assert_eq!(link.count(37), 0);
        assert!(r.progress.is_empty());
    }

    #[test]
    fn abort_stops_midway() {
        let link = Fake::ready();
        let abort = || (link.count(37) >= 10).then_some(UploadError::Aborted);
        let r = run_with(&link, 0, &[full_frame()], &abort);
        assert_eq!(r.result, Err(UploadError::Aborted));
        // Denetim her 64 pakette: 64'ten sonrası gitmez.
        assert_eq!(link.count(37), 64);
        assert!(!r.pauses.contains(&500));
        assert!(!r.progress.contains(&100));
    }

    #[test]
    fn abort_at_end_is_not_success() {
        let link = Fake::ready();
        let abort = || (link.count(37) == 586).then_some(UploadError::Aborted);
        let r = run_with(&link, 0, &[full_frame()], &abort);
        assert_eq!(r.result, Err(UploadError::Aborted));
        assert!(!r.progress.contains(&100));
    }

    #[test]
    fn gif_uses_union_rect_and_frame_index() {
        let link = Fake::ready();
        let frames = [frame(&[(10, 20)], 40), frame(&[(13, 22)], 50)];
        assert_eq!(run(&link, 3, &frames).result, Ok(()));
        let sent = link.sent.borrow();
        assert_eq!(link.count(165), 1);
        assert_eq!(&sent[0].0[1..4], &[0, 2, 40]);
        assert_eq!(&sent[0].0[8..12], &[10, 20, 14, 23]);
        // 4*3*2 = 24 bayt: kare başına tek paket, index = kare sırası.
        assert_eq!(sent.len(), 3);
        assert_eq!(&sent[1].0[1..7], &[0, 2, 40, 0, 0, 24]);
        assert_eq!(&sent[2].0[1..7], &[1, 2, 50, 0, 0, 24]);
    }

    #[test]
    fn single_frame_has_no_delay() {
        let link = Fake::ready();
        assert_eq!(run(&link, 0, &[frame(&[(1, 1)], 100)]).result, Ok(()));
        assert_eq!(link.sent.borrow()[0].0[3], 0);
    }

    #[test]
    fn driver_guard_blocks_before_first_packet() {
        let link = Fake::ready();
        link.driver_after.set(Some(0));
        let r = run(&link, 0, &[full_frame()]);
        assert_eq!(r.result, Err(UploadError::DriverRunning));
        assert!(link.sent.borrow().is_empty());
        assert_eq!(set_clock(&link, &time()), Err(UploadError::DriverRunning));
        assert!(link.sent.borrow().is_empty());
    }

    #[test]
    fn driver_appearing_mid_upload_stops_it() {
        let link = Fake::ready();
        link.driver_after.set(Some(100));
        let r = run(&link, 0, &[full_frame()]);
        assert_eq!(r.result, Err(UploadError::DriverRunning));
        assert_eq!(link.count(37), 128);
    }

    #[test]
    fn unplugged_dongle_is_device_error() {
        let link = Fake::ready();
        link.fail_after.set(Some(20));
        let r = run(&link, 0, &[full_frame()]);
        assert!(matches!(r.result, Err(UploadError::Device(_))));
        assert_eq!(link.sent.borrow().len(), 20);
    }

    #[test]
    fn invalid_input_sends_nothing() {
        let link = Fake::ready();
        let short = Frame {
            rgb: vec![0; 9],
            delay_ms: 0,
        };
        let many: Vec<Frame> = (0..195).map(|_| frame(&[], 0)).collect();
        for (layer, frames) in [
            (0, &[][..]),
            (0, std::slice::from_ref(&short)),
            (5, &[full_frame()][..]),
            (0, &many[..]),
        ] {
            let r = run(&link, layer, frames);
            assert!(matches!(r.result, Err(UploadError::Invalid(_))));
        }
        assert!(link.sent.borrow().is_empty());
    }

    fn time() -> ClockTime {
        ClockTime {
            year: 2026,
            month: 12,
            day: 14,
            hour: 9,
            minute: 30,
            second: 0,
        }
    }

    #[test]
    fn erase_checks_driver_and_response() {
        let mut link = Fake::default();
        assert!(matches!(erase(&link), Err(UploadError::Invalid(_))));
        link.erase_ok = true;
        assert_eq!(erase(&link), Ok(()));
        assert_eq!(link.count(172), 2);
        link.driver_after.set(Some(0));
        assert_eq!(erase(&link), Err(UploadError::DriverRunning));
        assert_eq!(link.count(172), 2);
    }

    #[test]
    fn set_clock_sends_one_packet() {
        let link = Fake::default();
        assert_eq!(set_clock(&link, &time()), Ok(()));
        assert_eq!(*link.sent.borrow(), vec![clock_packet(&time()).unwrap()]);
        let bad = ClockTime { month: 0, ..time() };
        assert!(matches!(
            set_clock(&link, &bad),
            Err(UploadError::Invalid(_))
        ));
        assert_eq!(link.sent.borrow().len(), 1);
    }

    #[test]
    fn mouse_link_without_dongle_has_no_screen() {
        let mouse = FakeMouse::new();
        assert!(matches!(
            DongleScreen::new(&mouse),
            Err(UploadError::NotDongle)
        ));
    }
}
