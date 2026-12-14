# Faz 4: Stand ekranı Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Kullanıcı 128×128 stand ekranına resim, GIF ve kendi tasarladığı canlı panoyu (pil, DPI, profil, tarih, metin) gönderebilsin, programda güncel ekranı görebilsin, standın saatini eşitleyebilsin.

**Architecture:** Yeni saf `apex-screen` crate'i tasarımı çizer (arka plan parçası ve pencere aynı kodu kullanır); `apex-proto::screen` paketleri kurar; aygıt işçisi yüklemeyi yapar; hub yıpranma politikasıyla otomatik güncellemeyi yönetir; pencere "Ekran" sayfasında önizler ve boru üzerinden komut verir.

**Tech Stack:** Rust, `image` (yalnızca png, jpeg, gif), `fontdue` (yazı tipi çalışma anında `C:\Windows\Fonts\segoeui.ttf`), Slint 1.19, hidapi.

**Spec:** `docs/superpowers/specs/2026-12-13-apexpanel-design.md` §6.5, §8b; `docs/protocol.md` "Stand ekranı".

## Global Constraints
- Yasak komutlar (protocol.md) hiçbir kipte gönderilmez; 44/172 (ekran silme) dahil.
- Orijinal sürücü çalışırken yazma yok (her yazmadan önce taze denetim).
- İçerik flash'ta: canlı panoda saat parçacığı yok; otomatik güncelleme sınırlı ve sınır pencerede açıkça yazılı.
- Arka plan boşta ≤ 8 MB, pencere ≤ 50 MB, exe ≤ 10 MB, ağ trafiği yok.
- Kullanıcıya görünen her metin Türkçe.
- Bağımlılık yalnızca yukarıdakiler; `image` `default-features = false`.

## Review Focus
1. Yükleme sürerken alıcı çıkarsa ya da orijinal sürücü açılırsa: kalan paketler gönderilmez, ekran "son gönderilen" olarak kaydedilmez, hata pencerede görünür, program takılmaz.
2. Bozuk, dev boyutlu ya da sıfır kareli resim/GIF: süreç çökmez (`panic = "abort"`), Türkçe hata döner.
3. DPI tuşuna art arda basmak ve yeniden başlatmalar flash yazma sayısını sınırın üstüne çıkaramaz (sayaç diskte).
4. Pil/DPI bilinmiyorken (fare uykuda) pano "?" yerine son bilinen değeri ya da "--" çizer ve yalnızca bu yüzden yazmaz.
5. Kayıtlı tasarımın resim dosyası silinmişse: çizim düz renge düşer, uyarı verir; otomatik güncelleme yazmaz.

---

### Task 1: Protokol (`apex-proto`) ve güvenlik süzgeci
**Eleman:** kidemli-muhendis.
**Files:** Create `crates/apex-proto/src/screen.rs`; Modify `crates/apex-proto/src/{lib.rs,safety.rs,cmd.rs}`.

**Interfaces (Produces):**
```rust
pub const SCREEN_W: u16 = 128; pub const SCREEN_H: u16 = 128;
pub const CHUNK: usize = 56; pub const LAYERS: u8 = 5; pub const MAX_FRAMES: u8 = 194;
pub const PREPARE_CMD: u8 = 165; pub const DATA_CMD: u8 = 37; pub const CLOCK_CMD: u8 = 40;
pub struct Rect { pub left: u16, pub top: u16, pub right: u16, pub bottom: u16 } // right/bottom hariç
pub struct FrameHeader { pub index: u8, pub count: u8, pub delay_ms: u8, pub rect: Rect }
pub struct ClockTime { pub year: u16, pub month: u8, pub day: u8, pub hour: u8, pub minute: u8, pub second: u8 }
pub enum ScreenError { Rect, Index, Count, Length, Time }
pub fn content_rect(rgb: &[u8]) -> Rect          // rgb = 128*128*3; siyah olmayanların kutusu, tamamen siyahsa tam ekran
pub fn encode_pixels(rgb: &[u8], rect: Rect) -> Vec<u8>  // RGB565 büyük-endian, SÜTUN öncelikli (x dış, y iç)
pub fn prepare_packet(h: &FrameHeader) -> Result<Packet, ScreenError>
pub fn data_packets(h: &FrameHeader, data: &[u8]) -> Result<Vec<Packet>, ScreenError>
pub fn prepare_ready(resp: &[u8; 64]) -> bool     // resp[0]==165 && resp[1]==1
pub fn clock_packet(t: &ClockTime) -> Result<Packet, ScreenError>
```
Paket düzeni (hepsi BIT7, `p[7]`):
- 165: `[1]` index, `[2]` count, `[3]` delay, `[4..6]` uzunluk düşük 16 bit LE, `[8..12]` left,top,right,bottom düşük bayt, `[12..16]` yüksek bayt, `[16..18]` uzunluk yüksek 16 bit LE.
- 37: `[1]` index, `[2]` count, `[3]` delay, `[4..6]` paket sırası u16 LE, `[6]` geçerli bayt (1..=56), `[8..64]` veri (sıfır dolgulu).
- 40: `[8..10]` yıl BE, `[10]` ay, `[11]` gün, `[12]` saat, `[13]` dakika, `[14]` saniye.
Sınırlar: `1 <= count <= MAX_FRAMES`, `count == 1` ise `index < LAYERS`, `count > 1` ise `index < count`; rect ekran içinde ve boş değil; `data.len() == w*h*2`; saat alanları takvim aralığında, yıl 2020..=2099.

- [ ] Testler önce (`screen.rs`): `clock_matches_capture` (2026-12-13 17:56:23 → `28 00 00 00 00 00 00 D7 07 EA 0C 0D 11 38 17`, kalan 0); `pixels_are_column_major_be` (2×2 rect, kırmızı/yeşil/mavi/beyaz → `F8 00` (0,0), `00 1F` (0,1), `07 E0` (1,0), `FF FF` (1,1)); `content_rect_black_is_full`; `prepare_layout`; `chunks_count_and_last_len` (tam ekran 32768 bayt → 586 paket, son `[6]`=8, sıra 585 LE); `rejects_out_of_range` (index 5 & count 1, count 0, rect 129, kısa veri, ay 13).
- [ ] `safety.rs`: baş mühendisin güvenlik kararındaki kural (bu planın "Güvenlik kararı" bölümü) ve testleri.
- [ ] `cargo test -p apex-proto` geçer. Commit: `feat(proto): stand ekranı ve saat paketleri, güvenlik süzgeci`.

### Task 2: Gönderme ve yükleme akışı (`apex-hid`, `device/screen.rs`)
**Eleman:** kidemli-muhendis (Task 1 ile aynı eleman).
**Files:** Modify `crates/apex-hid/src/transport.rs`, `crates/apexpanel/src/device/mod.rs`; Create `crates/apexpanel/src/device/screen.rs`.

**Interfaces (Produces):**
```rust
// transport.rs: güvenlik süzgeci + kilit + zaman aşımlı gönderme; cevap okumaz.
pub fn send_only(&self, p: &Packet, mode: SafetyMode) -> Result<(), HidError>
// device/screen.rs
pub trait ScreenLink { fn prepare(&self, p: &Packet) -> Result<[u8; 64], HidError>; fn data(&self, p: &Packet) -> Result<(), HidError>; }
pub struct Frame { pub rgb: Vec<u8>, pub delay_ms: u8 }   // 128*128*3
pub enum UploadError { NotDongle, NotReady, DriverRunning, Aborted, Device(String), Invalid(String) }
pub fn upload(link: &dyn ScreenLink, layer: u8, frames: &[Frame], abort: &dyn Fn() -> Option<UploadError>,
              pause: &dyn Fn(Duration), progress: &mut dyn FnMut(u8)) -> Result<(), UploadError>
pub fn set_clock(link: &dyn ScreenLink, t: &ClockTime) -> Result<(), UploadError>
```
Akış (orijinalle aynı): tek kare `count=1,index=layer`; GIF `count=n,index=kare`, dikdörtgen tüm karelerin birleşimi. Yalnızca ilk kareden önce 165; `prepare_ready` olana kadar 100 ms arayla en çok 10 deneme, sonra 100 ms bekle; paket arası 1 ms; bitince 500 ms. `abort()` her 64 pakette ve her karede sorulur. Yalnızca alıcıda çalışır (kablolu farede ekran yok).

- [ ] Testler önce (`device/screen.rs`, sahte `ScreenLink`): `uploads_prepare_once_then_chunks`; `gives_up_after_10_not_ready` (hiç 37 gönderilmez); `abort_stops_midway` (kalan paket yok); `gif_uses_union_rect_and_frame_index`; `driver_guard_blocks_before_first_packet`.
- [ ] `cargo test` geçer. Commit: `feat(device): stand ekranı yükleme ve saat eşitleme`.

### Task 3: Ortak çizim crate'i (`apex-screen`)
**Eleman:** opencode; iki kez beceremezse muhendis.
**Files:** Create `crates/apex-screen/{Cargo.toml,src/{lib.rs,design.rs,render.rs,load.rs}}`; Modify `Cargo.toml` (workspace üyesi).

**Interfaces (Produces):**
```rust
// design.rs — serde kebab-case, hepsi Default/serde(default)
pub struct Design { pub name: String, pub background: Background, pub widgets: Vec<Widget> }
pub struct Background { pub color: [u8;3], pub image: Option<String>, pub fit: Fit, pub zoom: u16 /*%: 100..=800*/, pub offset_x: i16, pub offset_y: i16 }
pub enum Fit { Contain, Cover, Stretch }
pub struct Widget { pub kind: WidgetKind, pub x: i16, pub y: i16, pub size: u8 /*px 8..=96*/, pub color: [u8;3], pub text: String /*Text: metin, Image: dosya yolu*/ }
pub enum WidgetKind { BatteryPercent, BatteryBar, Dpi, Profile, Date, Text, Image }
pub struct Values { pub battery: Option<u8>, pub dpi: Option<u32>, pub profile: String, pub date: (u16,u8,u8) }
// render.rs
pub struct Renderer { .. }  impl Renderer { pub fn new() -> Result<Renderer, String>
  pub fn render(&mut self, d: &Design, v: &Values) -> Rendered
  pub fn bounds(&mut self, w: &Widget, v: &Values) -> (i16,i16,u16,u16) }
pub struct Rendered { pub rgb: Vec<u8> /*128*128*3*/, pub warnings: Vec<String> }
// load.rs
pub fn load_image(path: &Path) -> Result<image::RgbaImage, String>   // dosya ≤ 20 MB, kenar ≤ 8192
pub fn load_gif(path: &Path, fit: Fit) -> Result<Vec<(Vec<u8>, u8)>, String>  // kare ≤ 194; gecikme ms 1..=255'e kırpılır (0 → 100)
```
Metin biçimleri: pil `87%` / `--`; DPI `1600` / `--`; tarih `14.12.2026`; bar 40×(size/2) çerçeve + dolgu.

- [ ] Testler önce: `render_fills_background`, `widgets_clip_outside_screen` (x=-100 ve 200 panik yok), `unknown_battery_draws_dashes`, `missing_image_warns_and_uses_color`, `gif_over_limit_is_error`, `broken_file_is_error`, `design_toml_roundtrip`.
- [ ] `cargo test -p apex-screen` geçer. Commit: `feat(screen): ortak çizim crate'i`.

### Task 4: Arka plan: ayar, boru, yıpranma politikası
**Eleman:** kidemli-muhendis.
**Files:** Modify `crates/apexpanel/src/{config.rs,ipc.rs,hub.rs,events.rs,device/mod.rs}`, `crates/apexpanel/Cargo.toml`; Create `crates/apexpanel/src/logic/screen_policy.rs`, `crates/apexpanel/src/screen_store.rs`.

**Interfaces:**
- Consumes: Task 2 `upload`, `set_clock`; Task 3 `Design`, `Renderer`, `load_gif`.
- Produces:
```rust
// config.rs: Config.screen
pub struct ScreenCfg { pub designs: Vec<Design>, pub auto_design: Option<String>, pub auto_layer: u8, pub auto_min_minutes: u32, pub clock_sync: bool }
// ipc.rs
PipeRequest::{ ScreenSend { design: String, layer: u8 }, ScreenSendGif { path: String, fit: Fit }, ScreenStatus, ClockSync }
pub struct ScreenStatus { pub busy: bool, pub progress: u8, pub error: Option<String>, pub writes_today: u32, pub daily_cap: u32, pub next_auto_s: Option<u64>, pub layers: Vec<Option<String>> /*son gönderilen PNG yolu*/ , pub gif: Option<String> }
// logic/screen_policy.rs (saf): 
pub struct WriteLog { pub last_unix: u64, pub day: u32, pub count_today: u32, pub last_hash: u64 }
pub enum Verdict { Send, Unchanged, Wait(u64), CapReached }
pub fn auto_verdict(log: &WriteLog, hash: u64, now_unix: u64, day: u32, min_minutes: u32) -> Verdict
pub fn manual_verdict(log: &WriteLog, now_unix: u64) -> Result<(), u64>
```
Sayılar ve bekletmeler "Güvenlik kararı" bölümünden (`auto_min_minutes` 30'un altına inemez; `ScreenCfg`'ye `gif_enabled: bool`, `ScreenStatus`'a `writes_total: u32`; `ScreenSend` ve `ScreenSendGif`'e `confirmed: bool`). `screen_store.rs`: `%APPDATA%\ApexPanel\screen\` altında `log.json` (yazma ÖNCESİ sayaç artırılır), `layer<N>.png` (yalnızca başarılı yüklemeden sonra), seçilen resimlerin kopyaları.
Yükleme işçide koşar; boru isteği hemen cevaplanır, ilerleme `AppEvent::Screen` ile hub'a gelir. Saat: `clock_sync` açıksa alıcıya bağlanınca bir kez, ayrıca `ClockSync` komutuyla.

- [ ] Testler önce: `auto_unchanged_never_sends`, `auto_respects_min_interval`, `daily_cap`, `day_rollover_resets`, `manual_cooldown`, config'te `screen` alanı olmayan eski dosya yüklenir, `sanitize` katmanı/aralığı kırpar, boru JSON biçimleri.
- [ ] `cargo test` geçer. Commit: `feat(hub): ekran ayarları, boru komutları, yıpranma sınırı`.

### Task 5: Pencerede "Ekran" sayfası
**Eleman:** kidemli-muhendis.
**Files:** Create `crates/apexpanel/ui/pages/screen.slint`, `crates/apexpanel/src/ui/screen_page.rs`; Modify `ui/app.slint`, `ui/mod.rs`, `ui/model.rs`, `ui/filedlg.rs`, `Cargo.toml`.

**Consumes:** Task 3 `Renderer::render/bounds`, Task 4 boru komutları.

İçerik: 384×384 tuval (3×) `apex_screen` ile canlı değerlerle çizilir; parçacıklar fareyle sürüklenir, tutamaçla boyutlanır; arka plan resmi sürüklenerek kaydırılır, kaydırıcıyla yakınlaştırılır; parçacık ekle/sil, renk, boyut, metin; tasarım listesi (yeni, kopyala, adlandır, sil); katman 1–5 ve "Ekrana gönder"; ilerleme; otomatik güncelleme anahtarı + en kısa aralık + açıklama ("Ekran içeriği kalıcı belleğe yazılır; ömrü korumak için güncellemeler sınırlıdır: bugün X/Y. Saat bu yüzden panoda yok; standın kendi saatini eşitleyin."); "Saati eşitle"; GIF seç + tahmini süre + gönder; "Standdaki son görüntüler" küçük resimleri (programın gönderdiği; ekran geri okunamaz). Dosya sürükle-bırak: winit `DroppedFile` olayı yapılabiliyorsa eklenir, yoksa yalnızca dosya seç penceresi ve sonuçta belirtilir.

- [ ] Saf durum mantığı `model.rs`'de testle (parçacık taşıma sınırları, seçim, tasarım silme/yeniden adlandırmada `auto_design` güncellenmesi).
- [ ] `cargo test` ve `cargo clippy --all-targets -- -D warnings` geçer. Commit: `feat(ui): Ekran sayfası`.

### Task 6: Keşif aracı komutları
**Eleman:** opencode; olmazsa muhendis.
**Files:** Modify `tools/apexprobe/src/{main.rs,cmds.rs}`.
`apexprobe screen-test --yaz [--katman N]` (köşeleri farklı renkte sınama deseni, gönderim öncesi paket sayısı yazılır), `apexprobe clock --yaz`. `--yaz` olmadan yalnızca ne gönderileceğini yazar. Orijinal sürücü açıksa hata.

- [ ] `cargo test` geçer. Commit: `feat(probe): ekran sınama deseni ve saat`.

### Faz sonu
- [ ] agy `claude-opus-5-5-high` ön inceleme (diff dosyadan), ardından `bas-muhendis` tüm dal incelemesi; bulgular ilgili elemana.
- [ ] Release derleme ve ölçüm (arka plan boşta, pencere açık, exe boyutu).
- [ ] `docs/protocol.md`, `docs/ROADMAP.md`, hafıza, Gemini notu; `master`'a `--ff-only`, dal silinir.

## Güvenlik kararı
Baş mühendis, 2026-12-14 (JS ve kayda dayanır; 37/165 cihazda denenmedi).
- `safety.rs`: `WRITE_LIKE_GETS = [165]` (ReadOnly kipinde `NotARead`); `WRITE_ALLOWED = [5, 37, 40, 80, 83, 84, 165]`; 44/172 yasak listede kalır; 24, 25, 36, 41, 42 eklenmez.
- `safety::check_packet(p, mode)`: `check` + 37/40/165 için yük sınırları (BIT7 doğru; rect `left<right<=128`, `top<bottom<=128`, `[12..16]`=0; uzunluk = w*h*2 <= 32768, `[16..18]`=0; `count==1` ise `index<=4`, `2<=count<=194` ise `index<count`; 37'de sıra `< 586`, `1<=[6]<=56`, geçerli bayttan sonrası sıfır; 40'ta geçerli takvim, yıl 2000..=2099, saniye <= 59). `Transport::exchange` ve `send_only` `check_packet` kullanır.
- 37 ve 165 yalnızca yükleme akışından (`device/screen.rs`), 40 yalnızca `set_clock` üzerinden, sistem saatinden gönderilir.
- Yükleme: sürücü denetimi 165'ten önce, her 64 pakette ve bitişte; yarım yükleme sürdürülmez; hazır bayrağı gelmezse hiç 37 gitmez; başarısız katman "son gönderilen" olarak kaydedilmez.
- Yıpranma: otomatik pano varsayılan KAPALI; iki otomatik yazma arası en az 30 dk, günde en çok 24; elle gönderimde 10 sn koruma; elle + otomatik günde 50'yi aşınca her gönderimde onay; değişmeyen içerik yazılmaz (katman başına kalıcı özet); DPI/profil 60 sn sabit kalınca çizilir; otomatik panoda pil %10 adımla; sayaçlar (günlük + ömür boyu) yazmadan ÖNCE diske işlenir.
- Saat: bağlanınca, günde bir ve sistem saati 2 sn'den çok atlayınca; en sık dakikada bir.
- GIF: varsayılan kapalı (`screen.gif-enabled`), pencerede "deneysel" anahtarla açılır; kullanıcı sabit resim denemesinden sonra açar.
- Gönderilen her görüntünün PNG'si saklanır. Ekrandaki önceki içerik geri okunamaz, yedeklenemez.
- Bilinmeyenler (elle denemede netleşecek): 165'in silme zamanı, cevapsız 37 kaybı, 40'ın flash'a yazıp yazmadığı, gösterilen katmanın seçimi.
