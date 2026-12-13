# Faz 2: Arka plan parçası — Uygulama planı

> **Ajanlar için:** GEREKLİ ALT BECERİ: superpowers:subagent-driven-development (önerilen) ya da superpowers:executing-plans. Adımlar `- [ ]` ile izlenir. Görev dağıtımı kullanıcının genel CLAUDE.md'sindeki sınıflara göre yapılır; elemanlar commit atmaz, commit'i ana oturum atar.

**Hedef:** `apexpanel.exe` arka plan parçası: fareye güvenli ayar yazma (yalnızca izin listesindeki SET'ler, ilk yazmadan önce yedek), tepside pil yüzdesi, eşik bildirimleri, DPI göstergesi (OSD), öne gelen oyuna göre profil, tepsiden profil sabitleme, `config.toml`, Windows açılışı, orijinal sürücünün periyodik algılanıp HID'in bırakılması ve Faz 3 için adlandırılmış boru sunucusu.

**Mimari:** Yeni bin crate `crates/apexpanel` (tek exe; `--ui` Faz 3'te eklenir). Saf Win32 (`windows-sys`), Slint yok. İş parçacıkları: (1) **hub** = Win32 mesaj döngüsü (gizli pencere: tepsi, OSD, öne gelen pencere kancası, aygıt tak-çıkar bildirimi, zamanlayıcılar; tüm durum burada), (2) **aygıt işçisi** (Transport'ların tek sahibi; komutları kanaldan alır), (3) **DPI dinleyici** (MI_01 COL04, engelleyici okuma), (4) **boru sunucusu**. İşçiler hub'a `AppEvent` gönderir ve `PostMessageW(hwnd, WM_APP_EVENT)` ile uyandırır. Saf mantık (pil eşikleri, profil seçimi, yapılandırma, paket kodlayıcıları) G/Ç'siz ve birim testlidir.

**Teknoloji:** Rust stable (MSVC), `windows-sys` 0.61, `hidapi` 2 (mevcut), `serde` + `toml` + `serde_json`. Başka bağımlılık eklenmez (boyut ve bellek hedefi).

**Tasarım:** [docs/superpowers/specs/2026-12-13-apexpanel-design.md](../specs/2026-12-13-apexpanel-design.md) (§6.2–6.4, §6.6, §7, §8, §8b) · Protokol: [docs/protocol.md](../../protocol.md)

## Genel kısıtlar

- Yasak liste her modda mutlaktır (`safety::BLOCKED`, alıcı aralığında yalnızca F1/F7/FC/FD). Yazma modu ayrı bir `SafetyMode::Write`'tır ve yalnızca `WRITE_ALLOWED = [5 SET_PROFILE, 83 MOUSE_SET_OPTIONPARAM0, 84 MOUSE_SET_OPTIONPARAM1]` ile okumalara izin verir. Başka hiçbir SET (tuş matrisi dahil) bu fazda gönderilmez.
- İlk yazmadan önce yedek: `%APPDATA%\ApexPanel\backup-YYYYMMDD-HHMMSS.json` yoksa (config'te `backup_path` boşsa) önce yedek alınır; yedek alınamazsa yazma yapılmaz.
- Yazma yalnızca değer değişince: okunan ayar ile istenen aynıysa paket gönderilmez. Her yazmadan sonra geri okuma ile doğrulanır.
- Paket biçimleri orijinal sürücünün (2.1.94) `setMouseOption0/1` ve `setCurrentProfile` fonksiyonlarından alınmıştır (aşağıda Görev 1). SET paketleri BIT7 sağlamalıdır ve fareye röle ile gider (orijinal `dangledevtype = 2`).
- Orijinal sürücü (`AJAZZ Driver` ile ya da `iot_driver` ile başlayan `.exe`) çalışıyorsa hiçbir aygıt açılmaz; çalışırken açılırsa ≤ 5 sn içinde tüm HID tutamaçları bırakılır, kapanınca kendiliğinden devam edilir.
- Arka plan parçası boşta ≤ 8 MB özel çalışma kümesi (Görev Yöneticisi "Bellek (özel çalışma kümesi)" = `\Process(apexpanel)\Working Set - Private`), CPU ortalaması ≈ 0. Boşta yoklama yok; tek periyodik işler: pil 60 sn'de bir (F7, yalnızca alıcı), orijinal sürücü denetimi 5 sn'de bir.
- Ağ trafiği yok, yönetici izni yok. Kullanıcıya görünen her metin Türkçe.
- Ayar dosyası `%APPDATA%\ApexPanel\config.toml`. Bozuk dosyanın üstüne asla yazılmaz.
- Elemanlar commit atmaz. Her görevin sonunda `cargo test --workspace` ve `cargo clippy --workspace --all-targets -- -D warnings` temiz olmalı.

## İnceleme odağı

1. Fare kapalı/uykudayken profil uygulama ya da yedek: hub donmaz (tüm cihaz G/Ç'si işçide), yarım yazma olmaz, yedek ~9 sn sürmez (önce tek hızlı varlık sorgusu); fare gelince bekleyen profil uygulanır. → Görev 5 testleri.
2. Orijinal sürücü iş sırasında açılır: sürmekte olan alışveriş biter, yeni yazma başlamaz, DPI dinleyici dahil her tutamaç ≤ 5 sn'de kapanır; sürücü kapanınca yeniden bağlanır. → Görev 5 testleri.
3. Elle bozulmuş `config.toml` (TOML hatası, DPI 50–42000 dışında ya da 50'nin katı değil, 8'den çok kademe, bilinmeyen tarama hızı, var olmayan profile bağlı oyun): çökme yok, dosyanın üstüne yazılmaz, geçersiz değerler kırpılır, tepside uyarı. → Görev 3 testleri.
4. Hızlı alt-tab ve aynı profilin yeniden seçilmesi: gecikme dolmadan değişen öne gelen pencere yazma üretmez; ayarlar aynıysa paket gönderilmez. → Görev 3 (seçici) ve Görev 5 (fark) testleri.
5. Stand çıkarılıp takılır: tepsi "bağlı değil" gösterir, takılınca kendiliğinden bağlanır, DPI dinleyici yeniden başlar; ikinci `apexpanel.exe` sessizce çıkar. → Görev 4/5 elle doğrulama listesi.

---

### Görev 1: Yazma modu, SET kodlayıcıları ve keşif aracında yazma (K1 → `kidemli-muhendis`, inceleme `agy claude-opus-5-5-high`)

Kota kuralı (%60 üstü opus yok) nedeniyle K1 iş sonnet/high elemana verilir; ikinci göz Antigravity'deki Opus.

**Dosyalar:** Değiştir: `crates/apex-proto/src/safety.rs`, `crates/apex-proto/src/decode.rs`, `crates/apex-proto/src/lib.rs`, `tools/apexprobe/src/cmds.rs`. Oluştur: `crates/apex-proto/src/encode.rs`.

**Arayüzler (sonraki görevler kullanır):**
- `SafetyMode::{ReadOnly, Write}`; `SafetyError::NotAllowedWrite(u8)`; `pub const WRITE_ALLOWED: &[u8] = &[5, 83, 84]`.
- `encode::set_options0(get_reply: &[u8; 64], ch: &Options0Change) -> Packet`
- `encode::set_options1(get_reply: &[u8; 64], ch: &Options1Change) -> Result<Packet, EncodeError>`
- `encode::set_profile(slot: u8) -> Packet`
- `pub struct Options0Change { pub report_rate_hz: Option<u32>, pub debounce_ms: Option<u8>, pub lift_cutoff: Option<u8>, pub angle_snap: Option<bool>, pub x_sensitivity: Option<u8>, pub y_sensitivity: Option<u8> }` (`Default`)
- `pub struct Options1Change { pub active_stage: Option<u8>, pub stages: Option<Vec<u32>> }` (`Default`)
- `pub fn rate_code(hz: u32) -> Option<u8>` (8000→0x81, 4000→0x82, 2000→0x84, 1000→1, 500→2, 250→4, 125→8)
- `MouseOptions`'a eklenir: `flags: u16` (`[12..14]` LE), `sleep: SleepTimes { bt_s, bt_deep_s, rf_s, rf_deep_s: u16 }` (`[40..48]`, 4×u16 LE, saniye), `rate_code: u8`.
- `encode::EncodeError::{DpiOutOfRange(u32), TooManyStages, ActiveOutOfRange}`.

Paket düzenleri (orijinal JS, `main_ace02afb.js` ofset ~13.75 MB):
- **83 OPTIONPARAM0:** `[0]=83`, `[1..7]=0`, `[7]` BIT7, `[8]` profil, `[9]` hız kodu, `[10]` debounce, `[11]=0`, `[12..14]` bayraklar u16 LE (bit0 lightOff, bit1 wheelLightOff, bit2 smooth, bit3 ledSelect, bit4 powerSaveMode), `[14]` buttonChange, `[15]` wheelToButton, `[16]` buttonToWheel, `[24..32]` ışık, `[32..40]` logo ışığı, `[40..48]` uyku, `[50]` x hass., `[51]` y hass., `[52]` kaldırma, `[53]` açı yakalama, `[54..60]` 2 pil rengi RGB, `[60]` şarj anahtarı. Kodlayıcı GET cevabından **yalnızca** bu ofsetleri kopyalar (`[8..11]`, `[12..17]`, `[24..48]`, `[50..61]`), gerisi 0 (orijinal de yazmıyor), sonra değişiklikleri uygular.
- **84 OPTIONPARAM1:** `[0]=84`, `[1]` profil (GET cevabının `[1]`'i), `[2]` etkin kademe, `[3]` kademe üst sınırı (cevaptan, değişmez), `[7]` BIT7, `[8..24]` 8 X DPI u16 LE, `[24..40]` 8 Y DPI (gerçek cihazda X ile aynı; kodlayıcı ikisine aynı listeyi yazar, kullanılmayanlar 0), `[40..64]` 8 kademe rengi (cevaptan kopya). Kademeler 1..=`[3]` adet, her biri 50..=42000 ve 50'nin katı; etkin kademe < kademe sayısı.
- **5 SET_PROFILE:** `[0]=5`, `[1]=slot`, BIT7.

- [ ] **Adım 1: Güvenlik testleri.** `safety.rs`'e: `write_allows_only_allowlist` (Write'ta 5, 83, 84 ve 211 geçer; 80, 81, 37, 40, 9 → `NotAllowedWrite`), `blocked_rejected_in_write_mode` (`BLOCKED`'daki her değer ve F0–FF'de izinli dördü dışındakiler Write'ta da `Blocked`), `readonly_still_rejects_writes` (ReadOnly'de 83 → `NotARead`). Çalıştır: `cargo test -p apex-proto safety` → derleme hatası/başarısız.
- [ ] **Adım 2: `SafetyMode::Write`, `WRITE_ALLOWED`, `NotAllowedWrite` uygula.** Yasak liste ve alıcı aralığı denetimi moddan ÖNCE kalır. Testler geçer.
- [ ] **Adım 3: Kodlayıcı testleri (`encode.rs`).** Fikstür: `mouse-relay.txt`'teki gerçek 211 cevabı (`D3 00 00 00 00 00 00 2C 00 82 04 00 04 00 0C 01 01 …`) ve 212 cevabı (`D4 00 01 08 00 00 00 2B 90 01 20 03 B0 04 40 06 60 09 80 0C …`; dosyadan tam 64 bayt alınır). Testler:
  - `options0_unchanged_roundtrip`: değişiklik yokken paket `[0]=83`, `[8..64]` izinli ofsetlerde cevapla aynı, `[17..24]`, `[48..50]`, `[61..64]` sıfır, `[7]` BIT7 doğru (`apply_checksum` ile karşılaştır).
  - `options0_sets_rate_and_debounce`: 1000 Hz → `[9]=1`; debounce 8 → `[10]=8`; bilinmeyen hız (3000) → kodlayıcı alanı değiştirmez (değişikliğin `rate_code` ile önceden doğrulanması çağıranın işi; `Options0Change`'te hız `Option<u32>` olarak bilinen değerlerle sınırlı tutulur — `set_options0` bilinmeyeni yok sayar).
  - `options1_unchanged_roundtrip`: `[1..4]` ve `[8..64]` cevapla aynı, `[4..7]` sıfır.
  - `options1_sets_stages_x_and_y`: `[400, 800, 1600]` + etkin 2 → `[8..14]` ve `[24..30]` LE değerler, `[14..24]` ve `[30..40]` sıfır, `[2]=2`.
  - `options1_rejects_bad_values`: 42050, 75, 9 kademe, boş liste, etkin ≥ kademe sayısı → ilgili `EncodeError`.
  - `set_profile_packet`: `set_profile(1)` → `[0]=5`, `[1]=1`, BIT7.
  - `encoded_commands_pass_write_mode`: üç kodlayıcının paket komutu `check(_, Write)`'ten geçer.
- [ ] **Adım 4: `encode.rs`'i uygula** ve `lib.rs`'ten dışa aç. Testler geçer.
- [ ] **Adım 5: `decode_options0` alan aralıkları (Faz 1 açığı).** Test `options0_ranges`: hız kodu bilinmiyorsa `OutOfRange("tarama hızı")`, debounce > 50, x/y hassasiyet 0 ya da > 200, kaldırma > 10, açı yakalama > 1, profil > 7 → `OutOfRange`; gerçek fikstür geçer ve `sleep`, `flags=0x0004`, `rate_code=0x82` doğru çözülür. Uygula, `report_rate_hz` artık `u32` (bilinmeyen kod hata). Kullanan yerleri (`apexprobe`) uyarla.
- [ ] **Adım 6: `apexprobe` yazma alt komutları.** Hepsi `--yaz` bayrağı olmadan çalışmaz (bayraksız: ne gönderileceğini hex olarak basar, göndermez) ve `%APPDATA%\ApexPanel\backup-*.json` yoksa reddeder. Yalnızca `Dongle` üzerinden röle ile (`exchange_mouse(p, SafetyMode::Write)`):
  - `write-same <211|212> [--profile N]`: GET oku, değişikliksiz SET kur, gönder, ~200 ms bekle, yeniden oku, `[8..64]` farkını bas ("aynı" / fark baytları). Röle cevabı (ack) ham olarak da basılır; `NotReady` hata sayılmaz, "ack yok" diye basılır.
  - `set-dpi [--stage I --value V] [--active I]`: 212 oku, `Options1Change` ile kur, gönder, geri oku, karşılaştır.
  - `set-rate <hz>`, `set-debounce <ms>`: 211 üzerinden aynı akış.
  - `get-profile`: 133'ü BIT7 ile röleyle oku, `[1]`'i bas. `set-profile <0..7>`: 5'i gönder, sonra 133 ve 211 `[8]` ile doğrula.
  Birim testleri (aygıtsız): `--yaz`'sız komutun gönderilecek paketi doğru kurduğu (`build_*` saf fonksiyonları), yedek yoksa ret.
- [ ] **Adım 7:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` temiz. Commit (ana oturum): `feat: yazma modu, SET kodlayıcıları ve keşif aracında doğrulamalı yazma`.

### Görev 2: Gerçek cihazda yazma keşfi (ana oturum + kullanıcı)

**Dosyalar:** Oluştur: `docs/captures/write-probe.txt`. Değiştir: `docs/protocol.md`.

- [ ] **Adım 1:** Orijinal sürücü kapalı mı denetle; yeni yedek al (`apexprobe backup`).
- [ ] **Adım 2:** `write-same 212` ve `write-same 211` → fark yok beklenir; ack biçimini kaydet.
- [ ] **Adım 3:** `set-dpi --stage 5 --value 3250` → geri okumada değer görünür; sonra `--value 3200` ile geri al. `set-rate 1000` → geri al (`4000`).
- [ ] **Adım 4:** `get-profile`; `set-profile 1` → 133/211 `[8]` = 1 mi, DPI kademeleri profil 1'inkiler mi; `set-profile 0` ile geri dön. Sonuç: dahili yuva sayısı ve yuva değiştirmenin çalışıp çalışmadığı.
- [ ] **Adım 5 (kullanıcı, Görev 7'nin elle doğrulama listesine taşındı):** fare kapalıyken `status` (F7) ve `mget 212` süresi; fare açılınca tekrar. Sonuç: kapalıyken F7[2] ne döner (0? son değer? biçim hatası?).
- [ ] **Adım 6:** Bulguları `protocol.md`'ye etiketleriyle yaz; Görev 5'in profil uygulama yolunu (yuva ya da etkin yuvaya oku-değiştir-yaz) bu plana not düş. Commit: `docs: yazma keşfi`.

### Görev 3: Uygulama iskeleti, yapılandırma ve saf mantık (K3 → `muhendis`)

**Dosyalar:** Değiştir: kök `Cargo.toml` (members'a `crates/apexpanel`). Oluştur: `crates/apexpanel/Cargo.toml`, `src/main.rs`, `src/config.rs`, `src/autostart.rs`, `src/logic/mod.rs`, `src/logic/battery.rs`, `src/logic/profile_select.rs`.

**Arayüzler:**
- `config.rs`:
  ```rust
  pub struct Config { pub autostart: bool /*true*/, pub battery: BatteryCfg, pub osd: OsdCfg,
      pub default_profile: String /*"Varsayılan"*/, pub pinned_profile: Option<String>,
      pub switch_delay_ms: u32 /*1000, 300..=10000*/, pub backup_path: Option<String>,
      pub profiles: Vec<Profile>, pub games: Vec<GameBinding> }
  pub struct BatteryCfg { pub notify: bool /*true*/, pub thresholds: Vec<u8> /*[20, 10]*/ }
  pub struct OsdCfg { pub enabled: bool /*true*/, pub duration_ms: u32 /*1500, 500..=5000*/, pub position: OsdPosition /*BottomCenter*/ }
  pub enum OsdPosition { BottomCenter, TopCenter, Center }   // serde: "bottom-center" vb.
  pub struct Profile { pub name: String, pub dpi_stages: Vec<u32>, pub active_stage: u8,
      pub report_rate_hz: u32, pub debounce_ms: u8, pub lift_cutoff: u8, pub angle_snap: bool }
  pub struct GameBinding { pub exe: String, pub profile: String }
  pub fn app_dir() -> PathBuf                       // %APPDATA%\ApexPanel
  pub enum LoadOutcome { Missing, Loaded(Vec<String> /*kırpma uyarıları*/), Broken(String) }
  impl Config { pub fn load(path: &Path) -> (Config, LoadOutcome); pub fn save(&self, path: &Path) -> io::Result<()>;
               pub fn sanitize(&mut self) -> Vec<String>; pub fn profile(&self, name: &str) -> Option<&Profile> }
  ```
  `serde(default)` her alanda; kebab-case anahtarlar. `save` önce `config.toml.tmp`'ye yazar sonra `MoveFileExW(REPLACE_EXISTING)` / `std::fs::rename` ile değiştirir. `Broken` durumunda çağıran asla `save` etmez (hub bayrağı tutar).
- `autostart.rs`: `pub fn set(enabled: bool, exe: &Path) -> io::Result<()>`, `pub fn is_set(exe: &Path) -> bool`. HKCU `Software\Microsoft\Windows\CurrentVersion\Run`, değer adı `ApexPanel`, veri `"<exe tam yolu>"` (tırnaklı). `windows-sys` `Win32_System_Registry`.
- `logic/battery.rs`: `pub struct BatteryAlerter { .. }`, `pub fn new(thresholds: &[u8]) -> Self`, `pub fn update(&mut self, pct: u8) -> Option<u8>` (bildirilecek eşik).
- `logic/profile_select.rs`: `pub fn select<'a>(cfg: &'a Config, foreground_exe: Option<&str>) -> &'a str` — sabitlenmiş profil varsa o; yoksa `games`'te exe adı (yalnızca dosya adı, büyük/küçük harf duyarsız) eşleşirse onun profili; yoksa `default_profile`. Var olmayan profile işaret eden bağ yok sayılır.
- `main.rs`: `#![windows_subsystem = "windows"]`; tek örnek: `CreateMutexW("Local\\ApexPanel-Arka")`, `ERROR_ALREADY_EXISTS` ise sessizce çık. Bu görevde yalnızca yapılandırmayı yükleyip `autostart`'ı eşitler ve çıkar (hub Görev 4'te).

- [ ] **Adım 1: Yapılandırma testleri** (`config.rs` içinde, geçici klasörle): `missing_file_gives_defaults` (Missing, varsayılanlar yukarıdaki değerler), `roundtrip_save_load`, `broken_toml_is_broken_and_untouched` (dosya içeriği bayt bayt aynı kalır), `sanitize_clamps` (DPI 30→50, 42100→42000, 1625→1600 (50'ye yuvarla), 9 kademe→8, `active_stage` ≥ kademe→0, bilinmeyen hız 3000→1000, debounce 0→1 ve 60→50, eşikler 0/>100 atılır ve azalan sıralanır, `switch_delay_ms` ve `duration_ms` sınırlara kırpılır, boş profil listesi bırakılır), `games_to_missing_profile_reported`.
- [ ] **Adım 2: `BatteryAlerter` testleri:** `fires_each_threshold_once` (25→20 bildirir 20; 19 sessiz; 10 bildirir 10; 9 sessiz), `jump_over_two_fires_lowest_only` (30→8 yalnızca 10), `rearms_after_charge` (8'den 15'e: 10 yeniden kurulur — yeniden kurma eşiği `eşik + 5`; 25'e: 20 de kurulur), `noise_does_not_refire` (20,21,20,21 → tek bildirim), `startup_below_threshold_fires_once` (ilk okuma 15 → 20 bir kez).
- [ ] **Adım 3: `select` testleri:** `pinned_wins`, `game_match_case_insensitive` (`C:\Games\CS2.EXE` → `cs2.exe` bağı), `unknown_exe_gives_default`, `binding_to_missing_profile_ignored`, `none_foreground_gives_default`.
- [ ] **Adım 4:** Uygula; `autostart` için `#[ignore]` gerçek kayıt testi (yaz → `is_set` → sil). Testler ve clippy temiz. Commit: `feat(app): iskelet, config.toml, Windows açılışı, pil ve profil seçim mantığı`.

### Görev 4: Win32 hub: tepsi, bildirim, OSD, öne gelen pencere (K2 → `kidemli-muhendis`)

**Dosyalar:** Oluştur: `crates/apexpanel/src/hub.rs` (pencere sınıfı, mesaj döngüsü, durum), `src/tray.rs`, `src/osd.rs`, `src/icon.rs`, `src/foreground.rs`, `src/events.rs`. Değiştir: `src/main.rs`.

**Arayüzler:**
- `events.rs`:
  ```rust
  pub enum AppEvent { Device(DeviceStatus), Battery(Option<u8>), DpiStage(u8), ProfileApplied(String),
      DriverConflict(bool), Error(String), Pipe(PipeRequest, mpsc::Sender<PipeResponse>) }
  pub enum DeviceCmd { ApplyProfile(Profile), ReadSettings(mpsc::Sender<Result<Profile, String>>),
      RestoreBackup(mpsc::Sender<Result<(), String>>), Rescan, Shutdown }
  pub struct DeviceStatus { pub connected: bool, pub mouse_awake: bool, pub dpi_stages: Vec<u32>, pub active_stage: u8 }
  pub struct EventSink { tx: mpsc::Sender<AppEvent>, hwnd: isize }  // send() = tx.send + PostMessageW(WM_APP_EVENT)
  ```
  (`PipeRequest`/`PipeResponse` Görev 6'da tanımlanır; bu görevde `events.rs`'te boş yer tutucu enum olarak açılır.)
- `icon.rs`: `pub fn battery_icon(pct: Option<u8>, warn: bool) -> HICON` — 32×32 DIB, GDI ile yüzde sayısı (yoksa "–"), `warn` iken kırmızı zemin; eski simge `DestroyIcon` ile bırakılır.
- `tray.rs`: `Shell_NotifyIconW` (NIM_ADD/MODIFY/DELETE), ipucu `ApexPanel — Pil %86 — Profil: Varsayılan` (sürücü çakışmasında `Orijinal AJAZZ sürücüsü açık — cihaz bırakıldı`, bağlı değilken `Stand bağlı değil`); `notify(title, text)` = NIF_INFO balonu (Windows bildirimi olarak görünür). `TaskbarCreated` mesajında simge yeniden eklenir.
- Tepsi menüsü (sağ tık): profil adları (radyo işaretli: sabitli olan), `Otomatik (oyuna göre)`, ayırıcı, `Windows açılışında başlat` (onay işaretli), ayırıcı, `Çıkış`. Sabitleme `config.pinned_profile`'a yazılır ve kaydedilir (config `Broken` değilse).
- `osd.rs`: `pub fn show(text: &str, dots: Option<(u8, u8)>, cfg: &OsdCfg)` — `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`, `WS_POPUP`; 32 bit DIB'e GDI ile çizim, `UpdateLayeredWindow` (yarı saydam koyu zemin ~%80, beyaz yazı "1600 DPI", altında kademe noktaları, etkin olan dolu); öne gelen pencerenin monitörünün çalışma alanında `position`'a göre (alt orta: alttan 10%); `duration_ms` sonra `SetTimer` ile gizlenir; yeniden çağrılırsa süre baştan başlar. Pencere bir kez oluşturulur, gizlenip yeniden kullanılır.
- `foreground.rs`: `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, …, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)`; geri çağrı yalnızca hub'a `SetTimer(ID_SWITCH, switch_delay_ms)` kurar (yeniden kurma süreyi sıfırlar). Zamanlayıcı dolunca `GetForegroundWindow` → `GetWindowThreadProcessId` → `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` → `QueryFullProcessImageNameW` → dosya adı; `profile_select::select` → etkin profilden farklıysa `DeviceCmd::ApplyProfile`.
- Hub ayrıca: `RegisterDeviceNotificationW` (HID arayüz sınıfı GUID `4D1E55B2-F16F-11CF-88CB-001111000030`) → `WM_DEVICECHANGE`'de `DeviceCmd::Rescan`; pil olayında `BatteryAlerter::update` → `notify("Fare pili azaldı", "Pil %N. Fareyi şarja takın.")` (`battery.notify` açıksa); `DpiStage(i)` → OSD `"{dpi} DPI"`; `ProfileApplied(name)` → OSD `"{name}"` + DPI satırı; config değişince `autostart::set`.

- [ ] **Adım 1:** `icon.rs` için test: `battery_icon(Some(86), false)` ve `None` geçerli (sıfır olmayan) HICON döndürür ve `DestroyIcon` başarılı.
- [ ] **Adım 2:** Hub'ı, tepsiyi, menüyü, bildirimi, OSD'yi ve öne gelen pencere kancasını uygula; `main.rs` hub'ı başlatır (aygıt işçisi henüz yok: sahte pil `None`).
- [ ] **Adım 3: Geçici tanı bayrağı** `--osd-test` (yalnızca debug derlemede): OSD'yi "1600 DPI" ve 4/6 nokta ile gösterir, 3 sn sonra çıkar — ana oturum ekran görüntüsüyle doğrular.
- [ ] **Adım 4:** Testler, clippy temiz; `cargo build --release` boyutu raporla. Commit: `feat(app): tepsi, bildirim, DPI göstergesi ve öne gelen pencere takibi`.

### Görev 5: Aygıt işçisi, DPI dinleyici, profil uygulama, yedek ve sürücü bekçisi (K2+, yazma yolu nedeniyle K1 incelemesi → `kidemli-muhendis`, inceleme `agy claude-opus-5-5-high`)

**Dosyalar:** Oluştur: `crates/apexpanel/src/device/mod.rs` (işçi döngüsü), `src/device/mouse.rs` (okuma/uygulama), `src/device/backup.rs`, `src/device/dpi_listener.rs`. Değiştir: `src/main.rs`, `src/hub.rs` (yalnızca işçiyi bağlama). Gerekirse `crates/apex-hid/src/lib.rs` (`Transport::with_io`'yu `pub` + `#[doc(hidden)]` yapmak, testlerde sahte G/Ç için).

**Arayüzler:**
- `device::spawn(sink: EventSink) -> mpsc::Sender<DeviceCmd>`.
- `mouse.rs`:
  ```rust
  pub trait MouseLink { fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError>; }
  // Dongle: Transport::exchange_mouse; WiredMouse: Transport::exchange(p, mode, 10 ms) (kablolu doğrulanmadı)
  pub fn read_profile(l: &dyn MouseLink) -> Result<(Profile, [u8;64] /*211*/, [u8;64] /*212*/), String>
  pub fn apply(l: &dyn MouseLink, want: &Profile, slot: u8) -> Result<ApplyOutcome, String>
  pub enum ApplyOutcome { Unchanged, Written { packets: u8 } }
  ```
  `apply`: 211 ve 212'yi oku → `Options0Change`/`Options1Change`'i yalnızca farklı alanlar için kur → değişiklik yoksa `Unchanged` (hiç SET yok) → SET 83 ve/veya 84 gönder (`SafetyMode::Write`) → yeniden oku, istenenle karşılaştır; uyuşmazsa hata (yeniden deneme yok). **Görev 2 sonucu (doğrulandı):** SET'lere ack gelmez (röle `NotReady` döner; hata sayılmaz, geri okuma doğrular); SET 84/83 yalnızca ETKİN yuvaya yazar; `set_profile` yuvayı değiştirir ve her yuvanın kendi ayarları vardır. Yol: varsayılan profil yuva 0, oyun profilleri yuva 1. `apply(l, want, slot)`: etkin yuva (211 `[8]`) `slot` değilse önce `set_profile(slot)` ve 211 `[8]` ile doğrula; sonra o yuvanın 211/212'sini oku, yalnızca farklı alanları yaz. Varsayılana dönüş çoğunlukla tek bir `set_profile(0)` olur. 212 `[3]` kademe sayısıdır; kodlayıcı kademe listesi verilince `[3]`'e uzunluğu yazar.
- `backup.rs`: `pub fn ensure(l: &dyn MouseLink, cfg_backup: &Option<String>) -> Result<Option<PathBuf>, String>` — config'te yol varsa ve dosya mevcutsa `None`; yoksa 211, 212 (profil 0..=1), 208, 209, 128, 143'ü okuyup `backup-YYYYMMDD-HHMMSS.json`'a (`{"tarih", "kaynak": "apexpanel", "fare": {"211": "hex", …}}`) yazar, yolu döndürür (hub config'e kaydeder). 208/209 yankısız cevaplar `InvalidResponse.raw`'dan alınır.
- Yazma kapısı: her `apply` ve `RestoreBackup` öncesi `ensure` başarılı olmalı; değilse yazma yapılmaz ve `AppEvent::Error`.
- Fare kapalı: işçi önce tek `212` okuması yapar; `NotReady` ise fare "uyuyor" sayılır, yedek ve yazma ertelenir, bekleyen profil saklanır; pil okumasında ya da DPI bildiriminde fare yeniden görülünce (yalnızca bir kez) uygulanır. Böylece yavaş yedek (~9 sn) olmaz.
- İşçi döngüsü: `recv_timeout(5 sn)`; her turda `guard::original_driver_running()` → çalışıyorsa tüm Transport'ları ve dinleyiciyi bırak (`AtomicBool` durdurma + `join`), `DriverConflict(true)`; kapanınca yeniden aç, `DriverConflict(false)`. Pil: 60 sn'de bir `F7` (`exchange`, ReadOnly) → `decode_relay_status` → `Battery(Some(pct))`; Görev 2'de fare kapalıyken F7[2]'nin anlamsız olduğu görüldüyse o durumda `Battery(None)`. Bağlı değilken yeniden tarama yalnızca `Rescan` ile ya da 30 sn'de bir.
- `dpi_listener.rs`: `pub fn spawn(info: VendorInputInfo, stop: Arc<AtomicBool>, sink: EventSink) -> JoinHandle<()>`; MI_01 (`interface_number == 1`, usage_page 0xFFFF, usage 1) açılır, `read_input(1 sn)` döngüsü, `decode_input_report` → `DpiStage`. Hata/çıkarılma → iş parçacığı biter, işçiye `Rescan`.
- İlk çalıştırma: config'te profil yoksa yedekten sonra `read_profile` ile "Varsayılan" profil oluşturulur (`AppEvent` ile hub'a, hub kaydeder).

- [ ] **Adım 1: Sahte `MouseLink` ile testler** (`mouse.rs`): `apply_same_settings_sends_nothing` (yalnızca 211/212 okundu, SET sayısı 0), `apply_dpi_change_sends_only_84`, `apply_rate_change_sends_only_83`, `apply_verifies_readback` (sahte bağlantı yazmayı yok sayarsa hata), `apply_never_sends_outside_allowlist` (gönderilen her komut `WRITE_ALLOWED` ya da okuma).
- [ ] **Adım 2: `backup.rs` testleri:** `ensure_skips_when_file_exists`, `ensure_writes_json_with_hex` (geçici klasör), `apply_refused_without_backup` (yedek yazılamazsa SET yok).
- [ ] **Adım 3: İşçi testleri** (sahte saat yok; mantık saf fonksiyona ayrılır): `pending_profile_applied_once_when_mouse_wakes`, `driver_conflict_releases_and_blocks_writes` (çakışma durumunda `ApplyProfile` bekletilir, SET yok).
- [ ] **Adım 4:** Uygula, hub'a bağla (`DeviceStatus` → tepsi ipucu, `ProfileApplied` → OSD).
- [ ] **Adım 5:** Testler, clippy temiz. Commit: `feat(app): aygıt işçisi, profil uygulama, yedek, DPI bildirimi ve sürücü bekçisi`.

### Görev 6: Adlandırılmış boru sunucusu (K3 → `muhendis`)

**Dosyalar:** Oluştur: `crates/apexpanel/src/ipc.rs` (mesaj türleri), `src/pipe.rs` (sunucu). Değiştir: `src/events.rs` (yer tutucuları kaldır), `src/hub.rs` (isteği karşıla), `src/main.rs`.

**Arayüzler (Faz 3'ün arayüzü buna yazar):**
- Boru: `\\.\pipe\ApexPanel`, `PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS`, tek örnek, sırayla bir istemci. Her ileti tek satır UTF-8 JSON + `\n`; satır en çok 64 KiB (aşan bağlantı kapatılır).
- `ipc.rs`:
  ```rust
  #[serde(tag = "cmd", rename_all = "snake_case")]
  pub enum PipeRequest { Status, GetConfig, SetConfig { config: Config }, ApplyProfile { name: String },
      Pin { name: Option<String> }, ReadMouse, RestoreBackup }
  pub struct PipeResponse { pub ok: bool, pub data: Option<serde_json::Value>, pub error: Option<String> }
  pub struct StatusData { pub connected: bool, pub mouse_awake: bool, pub battery: Option<u8>,
      pub active_profile: String, pub pinned: Option<String>, pub driver_conflict: bool,
      pub dpi_stages: Vec<u32>, pub active_stage: u8, pub config_broken: bool }
  ```
  `SetConfig`: `sanitize` → kaydet (config `Broken` iken de kaydedilir: kullanıcı arayüzden bilerek yazdı) → autostart eşitle. Her istek hub'da işlenir (`AppEvent::Pipe`), cevap kanalla döner (hub 5 sn'de cevaplamazsa `ok:false`).
- [ ] **Adım 1: Testler:** `request_json_shapes` (`{"cmd":"apply_profile","name":"CS2"}` ↔ enum), `oversized_line_rejected`, `pipe_roundtrip` (gerçek boru, test içinde ayrı ad `\\.\pipe\ApexPanel-test-<pid>`: istemci `Status` gönderir, sahte hub cevaplar).
- [ ] **Adım 2:** Uygula ve bağla. Testler, clippy temiz. Commit: `feat(app): Faz 3 için adlandırılmış boru sunucusu`.

### Görev 7: Ölçüm, elle doğrulama, belgeler ve faz sonu incelemesi (ana oturum; belge K4 → `yardimci`; inceleme `bas-muhendis` ya da kota doluysa `agy claude-opus-5-5-high`)

- [ ] **Adım 1:** `cargo build --release`; exe boyutu. Çalıştır, 2 dk boşta bekle; `Get-Counter '\Process(apexpanel)\Working Set - Private','\Process(apexpanel)\% Processor Time' -SampleInterval 5 -MaxSamples 12` → özel çalışma kümesi ≤ 8 MB, CPU ortalaması ≈ 0. Sonuçları rapora ve `ROADMAP.md`'ye yaz.
- [ ] **Adım 2: Elle doğrulama listesi** (ana oturum + kullanıcı): tepsi pil yüzdesi F7[2] ile aynı; eşikleri geçici olarak gerçek pilin üstüne alıp (ör. `[95, 90]`) bildirim bir kez gelir; DPI tuşu → OSD alt ortada ~1,5 sn; Notepad'i bir profile bağla → öne gelince yazma ve OSD'de profil adı, hızlı alt-tab'da yazma yok (günlük), geri dönüşte varsayılan; tepsiden sabitleme otomatiği durdurur; orijinal sürücü açılınca ≤ 5 sn'de bırakma ve tepsi uyarısı, kapanınca devam; stand çıkar/tak; ikinci örnek sessizce çıkar; Windows açılışı kaydı `reg query` ile.
- [ ] **Adım 3:** `docs/protocol.md` (yazma, yuva, kapalı fare), `docs/ROADMAP.md` (Faz 2 tamamlandı, ölçümler, Faz 3'e kalanlar), Gemini proje notu güncellenir.
- [ ] **Adım 4:** Tüm dal incelemesi; bulgular düzeltilir (ilgili görevin elemanına geri verilir).
- [ ] **Adım 5:** `master`'a hızlı ileri birleştir, hafıza güncellenir, kullanıcıya Türkçe tek rapor.
