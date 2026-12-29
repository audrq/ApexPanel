//! Stand ekranının hub tarafı: `%APPDATA%\ApexPanel\screen\` (yazma sayacı, son gönderilen
//! PNG'ler, seçilen resimlerin kopyaları) ve elle/otomatik gönderim kararları. Aygıta
//! dokunmaz; dönen işi hub işçiye verir.

use crate::config::ScreenCfg;
use crate::events::ScreenJob;
use crate::ipc::ScreenStatus;
use crate::logic::screen_policy::{
    auto_gate, auto_verdict, battery_step, manual_verdict, Verdict, WriteLog, AUTO_DAILY_CAP,
    CONFIRM_ABOVE, GIF_SLOT,
};
use apex_proto::screen::{ClockTime, LAYERS};
use apex_screen::{clamp_offset_pair, clamp_zoom, Design, Fit, GifQuality, Renderer, Values, WidgetKind};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// DPI/profil bu kadar sabit kalmadan otomatik pano çizilmez.
const STABLE: Duration = Duration::from_secs(60);
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// Resim kopyasının en uzun kenarı (bellek tepesini sınırlar).
const MAX_COPY_EDGE: u32 = 1024;

/// Yerel saat ve aynı anın milisaniye karşılığı (atlama denetimi için).
pub fn local_now() -> (ClockTime, i64) {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME düz veridir; GetLocalTime onu doldurur.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let time = ClockTime {
        year: t.wYear,
        month: t.wMonth as u8,
        day: t.wDay as u8,
        hour: t.wHour as u8,
        minute: t.wMinute as u8,
        second: t.wSecond as u8,
    };
    // Takvim günü -> 1970'ten beri gün.
    let (m, d) = (i64::from(t.wMonth), i64::from(t.wDay));
    let y = i64::from(t.wYear) - i64::from(m <= 2);
    let yoe = y % 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = y / 400 * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * 86_400
        + i64::from(t.wHour) * 3600
        + i64::from(t.wMinute) * 60
        + i64::from(t.wSecond);
    (time, secs * 1000 + i64::from(t.wMilliseconds))
}

/// Kararlarda kullanılan an.
#[derive(Clone, Copy)]
pub struct Now {
    pub unix: u64,
    /// (yıl, ay, gün), yerel.
    pub date: (u16, u8, u8),
    pub mono: Instant,
}

impl Now {
    pub fn read() -> Now {
        let (t, _) = local_now();
        Now {
            unix: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            date: (t.year, t.month, t.day),
            mono: Instant::now(),
        }
    }

    fn day(&self) -> u32 {
        u32::from(self.date.0) * 10_000 + u32::from(self.date.1) * 100 + u32::from(self.date.2)
    }
}

/// FNV-1a; 0 "bilinmiyor" demek olduğundan hiç 0 dönmez.
fn fnv(data: &[u8]) -> u64 {
    data.iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
        .max(1)
}

fn slot_file(slot: usize) -> String {
    if slot == GIF_SLOT {
        "gif.png".into()
    } else {
        format!("layer{slot}.png")
    }
}

/// Sayacı okur; dosya var ama okunamıyorsa sınırlar o gün dolmuş sayılır.
fn load_log(path: &Path, day: u32) -> WriteLog {
    let full = || WriteLog {
        day,
        count_today: CONFIRM_ABOVE,
        auto_today: AUTO_DAILY_CAP,
        ..WriteLog::default()
    };
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
            // Bir sonraki kayıt üzerine yazmadan önce bozuk hali saklanır.
            let _ = std::fs::write(path.with_extension("json.bad"), &b);
            full()
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => WriteLog::default(),
        Err(_) => full(),
    }
}

/// Tasarımlardaki resimleri `dir` altına kopyalar ve yolları kopyaya çevirir. Bulunamayan
/// dosyanın yolu olduğu gibi kalır (çizim uyarır).
pub fn import_images(dir: &Path, designs: &mut [Design]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut import = |path: &mut String| {
        let src = Path::new(path.as_str());
        if path.is_empty() || src.starts_with(dir) || !src.is_file() {
            return;
        }
        match copy_image(dir, src) {
            Ok(Some(copy)) => *path = copy.to_string_lossy().into_owned(),
            Ok(None) => {}
            Err(e) => warnings.push(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Could not copy image '{path}': {e}"),
                crate::i18n::Locale::ZhCn => format!("无法复制图片“{path}”：{e}"),
                crate::i18n::Locale::Tr => format!("Resim kopyalanamadı '{path}': {e}"),
            }),
        }
    };
    for d in designs {
        if let Some(p) = &mut d.background.image {
            import(p);
        }
        for w in &mut d.widgets {
            if w.kind == WidgetKind::Image {
                import(&mut w.text);
            }
        }
    }
    warnings
}

/// Yalnızca png/jpg/gif uzantılı ve 20 MB'ı aşmayan dosya kopyalanır (`None`: atlandı).
/// GIF dışındaki büyük resim `MAX_COPY_EDGE`'e küçültülüp PNG kaydedilir.
fn copy_image(dir: &Path, src: &Path) -> io::Result<Option<PathBuf>> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let Some(ext) = ext.filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "gif")) else {
        return Ok(None);
    };
    if src.metadata()?.len() > MAX_IMAGE_BYTES {
        return Ok(None);
    }
    let data = std::fs::read(src)?;
    let dst = dir.join(format!("img-{:016x}.{ext}", fnv(&data)));
    if dst.is_file() {
        return Ok(Some(dst));
    }
    std::fs::create_dir_all(dir)?;
    if ext != "gif" {
        let png = dst.with_extension("png");
        if png.is_file() {
            return Ok(Some(png));
        }
        // Çözülemeyen dosya aynen kopyalanır (çizim uyarır).
        if let Ok(img) = apex_screen::load_image(src) {
            let (w, h) = img.dimensions();
            let edge = w.max(h);
            if edge > MAX_COPY_EDGE {
                let fit = |v: u32| (v * MAX_COPY_EDGE / edge).max(1);
                image::imageops::thumbnail(&img, fit(w), fit(h))
                    .save_with_format(&png, image::ImageFormat::Png)
                    .map_err(io::Error::other)?;
                return Ok(Some(png));
            }
        }
    }
    std::fs::write(&dst, data)?;
    Ok(Some(dst))
}

/// Yazı tipi yalnızca çizim süresince bellekte kalır.
fn render(d: &Design, v: &Values) -> Result<apex_screen::Rendered, String> {
    Ok(Renderer::new()?.render(d, v))
}

/// Tasarımın resim dosyalarının boyut ve değişme zamanı (yeniden çizim gerekir mi).
fn file_stamps(d: &Design) -> Vec<Option<(u64, SystemTime)>> {
    d.background
        .image
        .iter()
        .chain(
            d.widgets
                .iter()
                .filter(|w| w.kind == WidgetKind::Image)
                .map(|w| &w.text),
        )
        .map(|p| {
            let m = std::fs::metadata(p).ok()?;
            Some((m.len(), m.modified().ok()?))
        })
        .collect()
}

/// Elle gönderim isteğinin sonucu.
pub enum Outcome {
    /// İşçiye verilecek yükleme (sayaç diske işlendi) ve çizim uyarıları.
    Upload(ScreenJob, Vec<String>),
    /// İçerik son gönderilenle aynı: yazılmadı.
    Unchanged,
}

pub struct ScreenCtl {
    dir: PathBuf,
    log: WriteLog,
    busy: bool,
    progress: u8,
    /// Son yükleme/eşitleme hatası.
    error: Option<String>,
    /// Otomatik panonun çizim uyarısı.
    warning: Option<String>,
    /// Süren yüklemenin yuvası ve özeti.
    pending: Option<(usize, u64)>,
    /// Süren iş ekran silme.
    erasing: bool,
    /// Son bilinen değerler (fare uyurken korunur).
    battery: Option<u8>,
    dpi: Option<u32>,
    profile: String,
    stable_since: Instant,
    /// Çizilip yazılmayacağı görülen girdiler (yeniden çizmemek için).
    rendered: Option<String>,
}

impl ScreenCtl {
    pub fn new(dir: PathBuf, now: Now) -> ScreenCtl {
        ScreenCtl {
            log: load_log(&dir.join("log.json"), now.day()),
            dir,
            busy: false,
            progress: 0,
            error: None,
            warning: None,
            pending: None,
            erasing: false,
            battery: None,
            dpi: None,
            profile: String::new(),
            stable_since: now.mono,
            rendered: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn note_battery(&mut self, pct: Option<u8>) {
        self.battery = pct.or(self.battery);
    }

    pub fn note_dpi(&mut self, dpi: u32, mono: Instant) {
        if self.dpi != Some(dpi) {
            self.dpi = Some(dpi);
            self.stable_since = mono;
        }
    }

    fn values(&self, profile: &str, now: Now, auto: bool) -> Values {
        Values {
            battery: match self.battery {
                Some(b) if auto => Some(battery_step(b)),
                b => b,
            },
            dpi: self.dpi,
            profile: profile.to_string(),
            date: now.date,
        }
    }

    fn save_log(&self, log: &WriteLog) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("log.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(log)?)?;
        std::fs::rename(&tmp, self.dir.join("log.json"))
    }

    /// Yazmadan ÖNCE sayacı diske işler; işlenemezse yükleme başlamaz.
    fn begin(&mut self, slot: usize, hash: u64, auto: bool, now: Now) -> Result<(), String> {
        let mut log = self.log.clone();
        log.record(now.unix, now.day(), auto, slot);
        self.save_log(&log).map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not save write counter; upload cancelled: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法保存写入计数，已取消发送：{e}"),
            crate::i18n::Locale::Tr => format!("Yazma sayacı kaydedilemedi, gönderilmedi: {e}"),
        })?;
        self.log = log;
        // Yarım kalan yükleme "son gönderilen" görünmesin.
        let _ = std::fs::remove_file(self.dir.join(slot_file(slot)));
        self.pending = Some((slot, hash));
        self.erasing = false;
        self.busy = true;
        self.progress = 0;
        self.error = None;
        self.rendered = None;
        Ok(())
    }

    /// Elle gönderimin ortak denetimleri; `false`: içerik aynı, yazılmayacak.
    fn manual(
        &mut self,
        slot: usize,
        hash: u64,
        force_same: bool,
        wear_ok: bool,
        now: Now,
    ) -> Result<bool, String> {
        if !force_same && self.log.hashes[slot] == hash {
            return Ok(false);
        }
        // Saat geri alınmışsa bekleme şimdiden sayılır (yoksa hiç bitmez).
        if self.log.last_unix > now.unix {
            self.log.last_unix = now.unix;
            return Err(crate::i18n::pick(
                "System clock moved backward; wait 10 s",
                "系统时间发生了回退，请等待 10 秒",
                "Sistem saati geri alınmış; 10 sn bekleyin",
            )
            .into());
        }
        manual_verdict(&self.log, now.unix).map_err(|s| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Wait {s} s before sending again"),
            crate::i18n::Locale::ZhCn => format!("请等待 {s} 秒后再发送"),
            crate::i18n::Locale::Tr => format!("Yeni gönderim için {s} sn bekleyin"),
        })?;
        if let Some(n) = self.log.needs_confirm(now.day()).filter(|_| !wear_ok) {
            return Err(format!("onay_gerekli:{n}"));
        }
        self.begin(slot, hash, false, now)?;
        Ok(true)
    }

    /// Ekran silmeyi başlatır: "son gönderilen" özetleri ve küçük resimler silmeden ÖNCE
    /// unutulur (aynı resim yeniden gönderilebilsin). `last_unix` otomatik panonun hemen
    /// ardından yazmasını önler.
    pub fn start_erase(&mut self, now: Now) -> Result<Outcome, String> {
        self.check_idle()?;
        let mut log = self.log.clone();
        log.hashes = Default::default();
        log.last_unix = now.unix;
        self.save_log(&log).map_err(|e| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not save write counter; erase cancelled: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法保存写入计数，已取消清空：{e}"),
            crate::i18n::Locale::Tr => format!("Yazma sayacı kaydedilemedi, silinmedi: {e}"),
        })?;
        self.log = log;
        for slot in 0..=GIF_SLOT {
            let _ = std::fs::remove_file(self.dir.join(slot_file(slot)));
        }
        self.pending = None;
        self.erasing = true;
        self.busy = true;
        self.progress = 0;
        self.error = None;
        self.rendered = None;
        Ok(Outcome::Upload(ScreenJob::Erase, Vec::new()))
    }

    fn check_idle(&self) -> Result<(), String> {
        if self.busy {
            return Err(crate::i18n::pick(
                "Previous upload is still in progress",
                "上一次上传仍在进行中",
                "Önceki yükleme sürüyor",
            )
            .into());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_design(
        &mut self,
        cfg: &ScreenCfg,
        name: &str,
        layer: u8,
        force_same: bool,
        wear_ok: bool,
        profile: &str,
        now: Now,
    ) -> Result<Outcome, String> {
        self.check_idle()?;
        if layer >= LAYERS {
            return Err(crate::i18n::pick(
                "Invalid screen slot",
                "无效的屏幕槽位",
                "Geçersiz ekran katmanı",
            )
            .into());
        }
        let design = cfg.design(name).ok_or_else(|| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Design not found: {name}"),
            crate::i18n::Locale::ZhCn => format!("未找到屏幕模板：{name}"),
            crate::i18n::Locale::Tr => format!("Tasarım bulunamadı: {name}"),
        })?;
        // Otomatik panonun kendisiyse aynı pil adımı: hemen ardından ikinci yazma olmasın.
        let auto = cfg.auto_design.as_deref() == Some(name) && cfg.auto_layer == layer;
        let out = render(design, &self.values(profile, now, auto))?;
        let slot = usize::from(layer);
        if !self.manual(slot, fnv(&out.rgb), force_same, wear_ok, now)? {
            return Ok(Outcome::Unchanged);
        }
        let job = ScreenJob::Layer {
            layer,
            rgb: out.rgb,
        };
        Ok(Outcome::Upload(job, out.warnings))
    }

    /// GIF içerik özeti: dosya baytları ve gönderim ayarları (sığdırma, akıcılık, zoom,
    /// kaydırma). Farklı ayarla gönderilen aynı dosya "aynı içerik" sayılmaz.
    fn gif_digest(
        data: &[u8],
        fit: Fit,
        quality: GifQuality,
        zoom: u16,
        offset_x: i16,
        offset_y: i16,
    ) -> u64 {
        let tag = match quality {
            GifQuality::Full => 0,
            GifQuality::Balanced => 1,
            GifQuality::Fast => 2,
        };
        let mut buf = Vec::with_capacity(data.len() + 8);
        buf.extend_from_slice(data);
        buf.push(fit as u8);
        buf.push(tag);
        buf.extend_from_slice(&zoom.to_le_bytes());
        buf.extend_from_slice(&offset_x.to_le_bytes());
        buf.extend_from_slice(&offset_y.to_le_bytes());
        fnv(&buf)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_gif(
        &mut self,
        path: &str,
        fit: Fit,
        quality: GifQuality,
        zoom: u16,
        offset_x: i16,
        offset_y: i16,
        force_same: bool,
        wear_ok: bool,
        now: Now,
    ) -> Result<Outcome, String> {
        self.check_idle()?;
        let read_err = |e: io::Error| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not read GIF: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法读取 GIF：{e}"),
            crate::i18n::Locale::Tr => format!("GIF okunamadı: {e}"),
        };
        let meta = std::fs::metadata(path).map_err(read_err)?;
        if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
            return Err(crate::i18n::pick(
                "GIF file can be at most 20 MB",
                "GIF 文件大小不能超过 20 MB",
                "GIF dosyası en fazla 20 MB olabilir",
            )
            .into());
        }
        let data = std::fs::read(path).map_err(read_err)?;
        // Geçerli bir GIF 2'den az veya 194'ten çok kare içeriyorsa işi kabul etme
        // (tek karelik GIF sabit resim akışına yönlendirilir). Doğrulama sayacı artırmadan,
        // resmi silmeden ve bekleme işini başlatmadan önce yapılır.
        let frames = apex_screen::count_gif_frames(&data)?;
        if frames < 2 {
            return Err(crate::i18n::pick(
                "GIF must have at least 2 frames",
                "GIF 至少需要包含 2 帧",
                "GIF en az 2 kare olmalı",
            )
            .into());
        }
        if frames > 194 {
            return Err(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("GIF can have at most 194 frames: '{path}'"),
                crate::i18n::Locale::ZhCn => format!("GIF 最多支持 194 帧：'{path}'"),
                crate::i18n::Locale::Tr => format!("GIF en fazla 194 kare içerebilir: '{path}'"),
            });
        }
        // Hub istemciden gelen değerleri kırpar (zoom 100..=800, makul kaydırma).
        let zoom = clamp_zoom(zoom);
        let (offset_x, offset_y) = clamp_offset_pair(offset_x, offset_y);
        let hash = Self::gif_digest(&data, fit, quality, zoom, offset_x, offset_y);
        if !self.manual(GIF_SLOT, hash, force_same, wear_ok, now)? {
            return Ok(Outcome::Unchanged);
        }
        let job = ScreenJob::Gif {
            path: path.to_string(),
            fit,
            quality,
            zoom,
            offset_x,
            offset_y,
        };
        Ok(Outcome::Upload(job, Vec::new()))
    }

    /// Otomatik pano: yazma gerekiyorsa işi döndürür. Yalnızca alıcı hazırken çağrılır.
    pub fn auto_tick(&mut self, cfg: &ScreenCfg, profile: &str, now: Now) -> Option<ScreenJob> {
        if self.profile != profile {
            self.profile = profile.to_string();
            self.stable_since = now.mono;
        }
        let Some(design) = cfg.auto_design.as_deref().and_then(|n| cfg.design(n)) else {
            self.warning = None;
            return None;
        };
        let unknown = design.widgets.iter().any(|w| match w.kind {
            WidgetKind::BatteryPercent | WidgetKind::BatteryBar => self.battery.is_none(),
            WidgetKind::Dpi => self.dpi.is_none(),
            _ => false,
        });
        let slot = usize::from(cfg.auto_layer.min(LAYERS - 1));
        let min = cfg.auto_min_minutes;
        if self.busy
            || unknown
            || now.mono.saturating_duration_since(self.stable_since) < STABLE
            || auto_gate(&self.log, now.unix, now.day(), min) != Verdict::Send
        {
            return None;
        }
        let values = self.values(profile, now, true);
        let key = format!("{slot} {design:?} {values:?} {:?}", file_stamps(design));
        if self.rendered.as_ref() == Some(&key) {
            return None;
        }
        let out = match render(design, &values) {
            Ok(out) if out.warnings.is_empty() => out,
            // Eksik resimle (düz renge düşmüş) pano kendiliğinden yazılmaz.
            r => {
                self.warning = r.map_or_else(Some, |o| o.warnings.into_iter().next());
                self.rendered = Some(key);
                return None;
            }
        };
        self.warning = None;
        let hash = fnv(&out.rgb);
        if auto_verdict(&self.log, slot, hash, now.unix, now.day(), min) != Verdict::Send {
            self.rendered = Some(key);
            return None;
        }
        if let Err(e) = self.begin(slot, hash, true, now) {
            self.error = Some(e);
            return None;
        }
        Some(ScreenJob::Layer {
            layer: slot as u8,
            rgb: out.rgb,
        })
    }

    pub fn progress(&mut self, percent: u8) {
        self.progress = percent;
    }

    pub fn fail(&mut self, msg: String) {
        self.error = Some(msg);
    }

    /// Yükleme bitti: yalnızca başarıda PNG ve özet saklanır.
    pub fn finish(&mut self, result: Result<(), String>, preview: Option<Vec<u8>>) {
        self.busy = false;
        let pending = self.pending.take();
        if let Err(e) = result {
            self.error = Some(e);
            return;
        }
        self.progress = 100;
        let Some((slot, hash)) = pending else { return };
        let mut log = self.log.clone();
        if slot == GIF_SLOT {
            // GIF'in flash alanı katmanlarla ortak olabilir.
            log.hashes[..GIF_SLOT].fill(0);
        }
        log.hashes[slot] = hash;
        if let Err(e) = self.save_log(&log) {
            self.error = Some(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Could not save write counter: {e}"),
                crate::i18n::Locale::ZhCn => format!("无法保存写入计数：{e}"),
                crate::i18n::Locale::Tr => format!("Yazma sayacı kaydedilemedi: {e}"),
            });
        }
        self.log = log;
        let Some(rgb) = preview else { return };
        let path = self.dir.join(slot_file(slot));
        let color = image::ExtendedColorType::Rgb8;
        if let Err(e) = image::save_buffer(path, &rgb, 128, 128, color) {
            self.error = Some(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Could not save uploaded preview: {e}"),
                crate::i18n::Locale::ZhCn => format!("无法保存已上传的预览图：{e}"),
                crate::i18n::Locale::Tr => format!("Gönderilen görüntü saklanamadı: {e}"),
            });
        }
    }

    pub fn status(&self, cfg: &ScreenCfg, now: Now) -> ScreenStatus {
        let (writes_today, auto_today) = self.log.writes_on(now.day());
        let next_auto_s = cfg.auto_design.as_ref().and_then(|_| {
            match auto_gate(&self.log, now.unix, now.day(), cfg.auto_min_minutes) {
                Verdict::Wait(s) => Some(s),
                Verdict::CapReached => None,
                _ => Some(0),
            }
        });
        let png = |slot| {
            let p = self.dir.join(slot_file(slot));
            p.is_file().then(|| p.to_string_lossy().into_owned())
        };
        ScreenStatus {
            busy: self.busy,
            progress: self.progress,
            erasing: self.busy && self.erasing,
            error: self.error.clone(),
            warning: self.warning.clone(),
            writes_today,
            auto_today,
            daily_cap: AUTO_DAILY_CAP,
            writes_total: self.log.total,
            next_auto_s,
            layers: (0..usize::from(LAYERS)).map(png).collect(),
            gif: png(GIF_SLOT),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_screen::{Background, Widget};

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p =
                std::env::temp_dir().join(format!("apexpanel-screen-{tag}-{}", std::process::id()));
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

    fn now(secs: u64) -> Now {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        Now {
            unix: 1_800_000_000 + secs,
            date: (2026, 12, 14),
            mono: *START.get_or_init(Instant::now) + Duration::from_secs(secs),
        }
    }

    /// Geçerli en küçük GIF: 1×1, istenen sayıda kare.
    fn make_gif(frame_count: usize) -> Vec<u8> {
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"GIF89a");
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.push(0xF0);
        b.push(0);
        b.push(0);
        b.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        for _ in 0..frame_count {
            b.extend_from_slice(&[0x21, 0xF9, 4, 0]);
            b.extend_from_slice(&10u16.to_le_bytes());
            b.extend_from_slice(&[0, 0]);
            b.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            b.push(2);
            b.push(2);
            b.extend_from_slice(&[0x4C, 0x01]);
            b.push(0);
        }
        b.push(0x3B);
        b
    }

    fn gif_err(r: Result<Outcome, String>) -> String {
        match r {
            Err(e) => e,
            Ok(_) => panic!("GIF kabul edilmemeliydi"),
        }
    }

    fn cfg(kind: WidgetKind) -> ScreenCfg {
        ScreenCfg {
            designs: vec![Design {
                name: "Pano".into(),
                widgets: vec![Widget {
                    kind,
                    ..Widget::default()
                }],
                ..Design::default()
            }],
            auto_design: Some("Pano".into()),
            ..ScreenCfg::default()
        }
    }

    fn send(c: &mut ScreenCtl, cfg: &ScreenCfg, force: bool, t: u64) -> Result<bool, String> {
        send_with(c, cfg, force, false, t)
    }

    fn send_with(
        c: &mut ScreenCtl,
        cfg: &ScreenCfg,
        force_same: bool,
        wear_ok: bool,
        t: u64,
    ) -> Result<bool, String> {
        c.send_design(cfg, "Pano", 1, force_same, wear_ok, "A", now(t))
            .map(|o| matches!(o, Outcome::Upload(..)))
    }

    #[test]
    fn counter_is_written_before_and_png_only_after_success() {
        let t = Tmp::new("manual");
        let cfg = cfg(WidgetKind::Dpi);
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert_eq!(send(&mut c, &cfg, false, 0), Ok(true));
        assert_eq!(load_log(&t.0.join("log.json"), 0).total, 1);
        assert!(send(&mut c, &cfg, false, 20).is_err(), "yükleme sürüyor");
        c.finish(Err("Yükleme durduruldu".into()), Some(vec![0; 49152]));
        let st = c.status(&cfg, now(20));
        assert!(!st.busy);
        assert_eq!(st.error.as_deref(), Some("Yükleme durduruldu"));
        assert_eq!(st.layers, vec![None; 5]);

        // Başarısız gönderim "aynı içerik" sayılmaz; 10 sn koruması geçerli.
        assert!(send(&mut c, &cfg, false, 5).unwrap_err().contains("5 sn"));
        assert_eq!(send(&mut c, &cfg, false, 20), Ok(true));
        c.finish(Ok(()), Some(vec![0; 49152]));
        let st = c.status(&cfg, now(20));
        assert!(st.layers[1].as_ref().unwrap().ends_with("layer1.png"));
        assert_eq!((st.writes_today, st.auto_today, st.writes_total), (2, 0, 2));
        assert_eq!(st.error, None);

        // Aynı içerik yazılmaz; `force_same` yine de gönderir.
        assert_eq!(send(&mut c, &cfg, false, 100), Ok(false));
        assert_eq!(send(&mut c, &cfg, true, 100), Ok(true));
    }

    #[test]
    fn over_50_needs_confirmation_and_broken_log_fails_closed() {
        let t = Tmp::new("confirm");
        std::fs::write(t.0.join("log.json"), "bozuk").unwrap();
        let cfg = cfg(WidgetKind::Dpi);
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert_eq!(send(&mut c, &cfg, false, 0), Err("onay_gerekli:50".into()));
        assert_eq!(c.status(&cfg, now(0)).next_auto_s, None);
        assert_eq!(
            std::fs::read(t.0.join("log.json.bad")).unwrap(),
            "bozuk".as_bytes()
        );
        // Aynı içerik onayı günlük 50 onayının yerine geçmez.
        assert_eq!(send(&mut c, &cfg, true, 0), Err("onay_gerekli:50".into()));
        assert_eq!(send_with(&mut c, &cfg, false, true, 0), Ok(true));
        c.finish(Ok(()), None);
        assert_eq!(send_with(&mut c, &cfg, false, true, 20), Ok(false));
        assert_eq!(
            send_with(&mut c, &cfg, true, false, 20),
            Err("onay_gerekli:51".into())
        );
    }

    #[test]
    fn clock_set_back_waits_ten_seconds() {
        let t = Tmp::new("clockback");
        let cfg = cfg(WidgetKind::Dpi);
        let mut c = ScreenCtl::new(t.0.clone(), now(3600));
        assert_eq!(send(&mut c, &cfg, false, 3600), Ok(true));
        c.finish(Ok(()), None);
        assert!(send(&mut c, &cfg, true, 0).is_err());
        assert!(send(&mut c, &cfg, true, 5).is_err());
        assert_eq!(send(&mut c, &cfg, true, 10), Ok(true));
    }

    #[test]
    fn single_frame_gif_is_rejected_before_counter() {
        let t = Tmp::new("gif-single");
        let path = t.0.join("tek.gif");
        let mut gif = Vec::new();
        gif.extend_from_slice(b"GIF89a");
        gif.extend_from_slice(&1u16.to_le_bytes());
        gif.extend_from_slice(&1u16.to_le_bytes());
        gif.extend_from_slice(&[0xF0, 0, 0, 0, 0, 0, 255, 255, 255]);
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
        gif.extend_from_slice(&[2, 2, 0x44, 0x01, 0, 0x3B]);
        std::fs::write(&path, gif).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        let err = match c.send_gif(
            &path,
            Fit::Contain,
            GifQuality::Full,
            100,
            0,
            0,
            false,
            false,
            now(0),
        ) {
            Err(e) => e,
            Ok(_) => panic!("tek karelik GIF kabul edilmemeli"),
        };
        assert!(err.contains("en az 2"), "{err}");
        assert_eq!(c.status(&cfg(WidgetKind::Dpi), now(0)).writes_total, 0);
        // Bozuk ya da geçersiz yapıdaki GIF sayacı artırmadan reddedilir.
        let path = t.0.join("bozuk.gif");
        std::fs::write(&path, b"GIF degil").unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert!(c
            .send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(0)
            )
            .is_err());
        let st = c.status(&cfg(WidgetKind::Dpi), now(0));
        assert_eq!(st.writes_total, 0);
        assert!(!st.busy);
        assert_eq!(st.gif, None);

        // 1×1 ama 2048'den büyük ya da 0 kenarlı GIF'lere de sayaç artmadan hata.
        for (w, h) in [(2049u16, 1u16), (1, 2049), (0, 1), (1, 0)] {
            let mut bytes = make_gif(2);
            bytes[6..8].copy_from_slice(&w.to_le_bytes());
            bytes[8..10].copy_from_slice(&h.to_le_bytes());
            let p = t.0.join(format!("boyut-{w}x{h}.gif"));
            std::fs::write(&p, bytes).unwrap();
            let err = gif_err(c.send_gif(
                &p.to_string_lossy(),
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(0),
            ));
            assert!(err.contains("GIF"), "{err}");
            assert_eq!(c.status(&cfg(WidgetKind::Dpi), now(0)).writes_total, 0);
        }

        // 195 kareli GIF de sınır aşımı nedeniyle sayaç artmadan reddedilir.
        let p = t.0.join("cok.gif");
        std::fs::write(&p, make_gif(195)).unwrap();
        let err = gif_err(c.send_gif(
            &p.to_string_lossy(),
            Fit::Contain,
            GifQuality::Full,
            100,
            0,
            0,
            false,
            false,
            now(0),
        ));
        assert!(err.contains("194"), "{err}");
        assert_eq!(c.status(&cfg(WidgetKind::Dpi), now(0)).writes_total, 0);

        // Sonlandırıcı baytı eksik GIF'i asıl çözücü de reddettiğinden sayaç artmadan hata.
        let mut bytes = make_gif(2);
        assert_eq!(bytes.pop(), Some(0x3B));
        let p = t.0.join("sonlandiricisiz.gif");
        std::fs::write(&p, bytes).unwrap();
        let err = gif_err(c.send_gif(
            &p.to_string_lossy(),
            Fit::Contain,
            GifQuality::Full,
            100,
            0,
            0,
            false,
            false,
            now(0),
        ));
        assert!(err.contains("GIF"), "{err}");
        assert_eq!(c.status(&cfg(WidgetKind::Dpi), now(0)).writes_total, 0);
    }

    #[test]
    fn gif_preview_is_saved_as_gif_png_for_thumbnails() {
        let t = Tmp::new("gif-thumb");
        let path = t.0.join("a.gif");
        std::fs::write(&path, make_gif(2)).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert!(matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(0)
            ),
            Ok(Outcome::Upload(ScreenJob::Gif { .. }, _))
        ));
        c.finish(Ok(()), Some(vec![42u8; 128 * 128 * 3]));
        let st = c.status(&cfg(WidgetKind::Dpi), now(0));
        let gif = st.gif.expect("GIF küçük resmi yolu");
        assert!(gif.ends_with("gif.png"), "{gif}");
        let img = apex_screen::load_image(Path::new(&gif)).unwrap();
        assert_eq!(img.dimensions(), (128, 128));
        assert!(st.layers.iter().all(Option::is_none));
    }

    #[test]
    fn successful_gif_forgets_layer_hashes() {
        let t = Tmp::new("gifhash");
        let path = t.0.join("a.gif");
        std::fs::write(&path, make_gif(2)).unwrap();
        let path = path.to_string_lossy().into_owned();
        let cfg = cfg(WidgetKind::Dpi);
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert_eq!(send(&mut c, &cfg, false, 0), Ok(true));
        c.finish(Ok(()), None);
        assert!(c
            .send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(20)
            )
            .is_ok());
        c.finish(Ok(()), None);
        assert_eq!(send(&mut c, &cfg, false, 40), Ok(true));
    }

    #[test]
    fn auto_waits_for_known_stable_values_and_limits_survive_restart() {
        let t = Tmp::new("auto");
        let cfg = cfg(WidgetKind::BatteryPercent);
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert!(c.auto_tick(&cfg, "A", now(0)).is_none());
        assert!(c.auto_tick(&cfg, "A", now(100)).is_none(), "pil bilinmiyor");
        c.note_battery(Some(87));
        c.note_battery(None);
        assert!(c.auto_tick(&cfg, "B", now(110)).is_none(), "profil yeni");
        assert!(c.auto_tick(&cfg, "B", now(169)).is_none());
        assert!(c.auto_tick(&cfg, "B", now(170)).is_some());
        c.finish(Ok(()), None);
        // Değişmeyen içerik (87 -> 85 aynı adım) yazılmaz.
        c.note_battery(Some(85));
        assert!(c.auto_tick(&cfg, "B", now(4000)).is_none());
        assert_eq!(c.status(&cfg, now(4000)).writes_total, 1);
        // Yeniden başlatma: aralık ve sayaç diskten gelir.
        let mut c = ScreenCtl::new(t.0.clone(), now(200));
        c.note_battery(Some(42));
        c.auto_tick(&cfg, "B", now(200));
        assert!(c.auto_tick(&cfg, "B", now(300)).is_none(), "30 dk dolmadı");
        assert!(c.auto_tick(&cfg, "B", now(2000)).is_some());
    }

    #[test]
    fn auto_never_writes_with_missing_image() {
        let t = Tmp::new("missing");
        let mut cfg = cfg(WidgetKind::Date);
        cfg.designs[0].background = Background {
            image: Some(t.0.join("yok.png").to_string_lossy().into_owned()),
            ..Background::default()
        };
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        c.auto_tick(&cfg, "A", now(0));
        assert!(c.auto_tick(&cfg, "A", now(100)).is_none());
        let st = c.status(&cfg, now(100));
        assert!(st.warning.unwrap().contains("Arka plan"));
        assert_eq!(st.error, None);
        assert_eq!(st.writes_total, 0);
    }

    #[test]
    fn gif_is_accepted_with_default_config() {
        let t = Tmp::new("gif");
        let path = t.0.join("a.gif");
        std::fs::write(&path, make_gif(2)).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert!(matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(0)
            ),
            Ok(Outcome::Upload(ScreenJob::Gif { .. }, _))
        ));
    }

    #[test]
    fn gif_hash_includes_settings_and_clamps_job() {
        let base = ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Full, 100, 0, 0);
        for other in [
            ScreenCtl::gif_digest(b"GIF89a", Fit::Cover, GifQuality::Full, 100, 0, 0),
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Balanced, 100, 0, 0),
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Fast, 100, 0, 0),
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Full, 150, 0, 0),
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Full, 100, 5, 0),
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Full, 100, 0, -5),
        ] {
            assert_ne!(base, other);
        }
        assert_eq!(
            base,
            ScreenCtl::gif_digest(b"GIF89a", Fit::Contain, GifQuality::Full, 100, 0, 0)
        );

        // Aynı dosya, farklı ayar: "aynı içerik" sayılmaz; değerler kırpılır.
        let t = Tmp::new("gif-hash");
        let path = t.0.join("a.gif");
        std::fs::write(&path, make_gif(2)).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert!(matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(0)
            ),
            Ok(Outcome::Upload(ScreenJob::Gif {
                zoom: 100,
                offset_x: 0,
                offset_y: 0,
                ..
            }, _))
        ));
        c.finish(Ok(()), None);
        assert!(matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                100,
                0,
                0,
                false,
                false,
                now(20)
            ),
            Ok(Outcome::Unchanged)
        ));
        let zoom_ok = matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Full,
                9999,
                32000,
                -32000,
                false,
                false,
                now(40)
            ),
            Ok(Outcome::Upload(ScreenJob::Gif {
                zoom: 800,
                offset_x: 4096,
                offset_y: -4096,
                ..
            }, _))
        );
        assert!(zoom_ok);
        c.finish(Ok(()), None);
        // Kalite değişince de yeni içerik sayılır.
        assert!(matches!(
            c.send_gif(
                &path,
                Fit::Contain,
                GifQuality::Balanced,
                800,
                4096,
                -4096,
                false,
                false,
                now(60)
            ),
            Ok(Outcome::Upload(..))
        ));
    }

    #[test]
    fn erase_forgets_last_sent_content() {
        let t = Tmp::new("erase");
        let cfg = cfg(WidgetKind::Text);
        let mut c = ScreenCtl::new(t.0.clone(), now(0));
        assert_eq!(send(&mut c, &cfg, false, 0), Ok(true));
        assert!(c.start_erase(now(0)).is_err(), "yükleme sürerken silinmez");
        c.finish(Ok(()), Some(vec![0; 128 * 128 * 3]));
        assert_eq!(send(&mut c, &cfg, false, 100), Ok(false));
        assert!(matches!(
            c.start_erase(now(100)),
            Ok(Outcome::Upload(ScreenJob::Erase, _))
        ));
        assert!(c.status(&cfg, now(100)).erasing);
        assert!(c.status(&cfg, now(100)).layers.iter().all(Option::is_none));
        c.finish(Ok(()), None);
        assert_eq!(send(&mut c, &cfg, false, 200), Ok(true));
    }

    #[test]
    fn large_images_are_shrunk_to_png() {
        let t = Tmp::new("shrink");
        let src = t.0.join("buyuk.png");
        image::RgbaImage::new(2048, 512).save(&src).unwrap();
        let copy = copy_image(&t.0.join("screen"), &src).unwrap().unwrap();
        let img = apex_screen::load_image(&copy).unwrap();
        assert_eq!(img.dimensions(), (1024, 256));
    }

    #[test]
    fn chosen_images_are_copied() {
        let t = Tmp::new("import");
        let src = t.0.join("resim.PNG");
        std::fs::write(&src, "veri").unwrap();
        let store = t.0.join("screen");
        let mut designs = cfg(WidgetKind::Image).designs;
        designs[0].widgets[0].text = src.to_string_lossy().into_owned();
        designs[0].background.image = Some("yok.png".into());
        assert!(import_images(&store, &mut designs).is_empty());
        let copy = PathBuf::from(&designs[0].widgets[0].text);
        assert!(copy.starts_with(&store));
        assert_eq!(std::fs::read(copy).unwrap(), b"veri");
        assert_eq!(designs[0].background.image.as_deref(), Some("yok.png"));
    }
}
