# Faz 3: Ayar penceresi — Uygulama planı

> **Ajan çalışanlar için:** GEREKLİ ALT BECERİ: superpowers:subagent-driven-development. Adımlar `- [ ]` ile izlenir.

**Amaç:** `apexpanel.exe --ui` ile açılan, arka plan parçasına `\\.\pipe\ApexPanel` borusundan bağlanan Slint ayar penceresi; fare ayarları, tuş atamaları, profiller ve oyun bağları, pil/OSD ayarları ve yedekten geri yükleme.

**Mimari:** Aynı exe, ayrı süreç. `--ui` dalı `main.rs`'te arka plan mutex'inden önce ayrılır; arka plan parçası Slint kodunu hiç çalıştırmaz. Pencere cihaza dokunmaz: tüm okuma/yazma boru üzerinden hub'a, oradan aygıt işçisine gider. Arayüz `Config`'in yerel kopyasını düzenler, "Kaydet ve uygula" ile `set_config` gönderir; hub kaydeder ve etkin profili yeniden uygular (yazma geri okumayla doğrulanır). Boru G/Ç'si ayrı bir iş parçacığında; sonuçlar `slint::invoke_from_event_loop` ile arayüze döner.

**Teknoloji:** Rust, Slint 1.19 (fluent stili, `renderer-software`, `backend-winit`), `windows-sys` 0.61, serde/serde_json/toml.

**Tasarım:** [docs/superpowers/specs/2026-12-13-apexpanel-design.md](../specs/2026-12-13-apexpanel-design.md) (§2, §6.1–6.3, §7, §8b). Protokol: [docs/protocol.md](../../protocol.md).

## Genel kısıtlar

- Pencere açıkken ≤ 50 MB özel çalışma kümesi (Görev Yöneticisi "özel çalışma kümesi"); kapanınca süreç biter.
- Arka plan parçası boşta ≤ 8 MB, CPU ≈ 0 (Faz 2'de 1,25 MB); Slint eklenince yeniden ölçülür.
- Exe ≤ 10 MB, yönetici izni yok, ağ trafiği yok.
- Kullanıcının gördüğü her metin Türkçe. Fluent stili, sistem açık/koyu temasını izler.
- Pencere cihaza doğrudan dokunmaz; yalnızca boru.
- Yazma: güvenlik süzgecinin izin listesi (`safety::WRITE_ALLOWED`) dışında komut gönderilmez; her SET'ten önce orijinal sürücü taze denetlenir, ilk yazmadan önce yedek alınır, her yazma geri okumayla doğrulanır. Yasak liste her modda geçerli.
- DPI 50–42.000, 50'şer adım, 1–8 kademe. Tarama hızları 125/250/500/1000/2000/4000/8000 Hz (kabloluda bağlantının desteklediği en yüksek değere kırpılır).
- Makro düzenleyici kapsam dışı.
- Commit'leri ana oturum atar; elemanlar commit atmaz.

## Dosya yapısı

| Dosya | Sorumluluk |
|---|---|
| `crates/apexpanel/build.rs`, `crates/apexpanel/ui/app.slint`, `ui/pages/*.slint` | Slint arayüzü (fluent), sayfa başına bir dosya |
| `crates/apexpanel/src/ui/mod.rs` | `--ui` girişi, tek örnek, pencere kurulumu, geri çağrıların bağlanması |
| `crates/apexpanel/src/ui/client.rs` | Boru istemcisi (bağlan, satır JSON istek/cevap, yeniden bağlan) |
| `crates/apexpanel/src/ui/bridge.rs` | G/Ç iş parçacığı; işleri sıraya alır, sonuçları olay döngüsüne taşır; 1 sn'lik `status` yoklaması |
| `crates/apexpanel/src/ui/model.rs` | Saf mantık (Slint'siz, birim testli): profil adlandırma/silme/kopyalama yayılımı, DPI kademe düzenleme, doğrulama |
| `crates/apexpanel/src/ui/keys.rs` | Tuş atama modeli ↔ arayüz listeleri, klavye yakalamadan HID koduna |
| `crates/apexpanel/src/ui/filedlg.rs` | Win32 `GetOpenFileNameW` ile exe seçimi |
| `crates/apex-proto/src/keys.rs` | Tuş atama kodlaması (4 baytlık giriş ↔ `KeyAction`), 80/208 paketleri |
| `crates/apexpanel/src/device/keys.rs` | Tuş matrisini okuma/yazma, geri okumayla doğrulama |
| `crates/apexpanel/src/hub.rs`, `tray.rs` | Tepsi tıklamasıyla pencereyi açma, yeni boru komutları |
| `crates/apexpanel/src/ipc.rs`, `config.rs` | Yeni istek türleri, `Profile.keys`, `StatusData.last_error` |
| `tools/apexprobe/src/cmds.rs` | Yedek denetiminin sıkılaştırılması; tuş matrisi ve kablolu keşif alt komutları |

## Sınıflandırma ve dağıtım

| Görev | Sınıf | Eleman | Paralellik |
|---|---|---|---|
| 1 Slint iskeleti + bellek ölçümü | K2 | kidemli-muhendis | 2 ile paralel |
| 2 Keşif aracı yedek denetimi | K3 | muhendis | 1 ile paralel |
| 3 Boru istemcisi + köprü | K3 | muhendis | 1'den sonra; 4 ile paralel |
| 4 Tepsiden açma + `last_error` | K3 | muhendis | 3 ile paralel |
| 5 Tuş matrisi protokolü (okuma, keşif, yazma) | K1 | kidemli-muhendis (5 saatlik kota %60'ı geçtiği için opus yerine), inceleme `agy gemini-4-neon-xhigh` | 3/4 bittikten sonra |
| 6 Fare sayfası | K2 | kidemli-muhendis | 5 ile paralel (farklı dosyalar) |
| 7 Profiller ve oyun bağları sayfası | K2 | kidemli-muhendis | 6'dan sonra |
| 8 Pil/gösterge + yedek sayfası | K3 | muhendis | 7'den sonra |
| 9 Tuşlar sayfası | K2 | kidemli-muhendis | 5 ve 8'den sonra |
| 10 Kablolu farede yazma | K2 | kidemli-muhendis | 5'ten sonra |
| 11 Ölçüm, belgeler, tüm dal incelemesi | K4 + K1 inceleme | yardimci; inceleme `agy gemini-4-neon-xhigh` | en son |

## İnceleme odağı

1. Arka plan parçası çalışmıyorken pencere açılır: "Arka plan çalışmıyor" + "Başlat" düğmesi; boru gelince kendiliğinden bağlanır. → Görev 3 testi `client_reports_missing_server`, Görev 8 elle test.
2. Pencere açıkken arka plan parçası kapanır/yeniden başlar: köprü bağlantıyı yeniden kurar, kaydedilmemiş değişiklikler kaybolmaz. → Görev 3 testi `bridge_reconnects_after_server_restart`.
3. Profil yeniden adlandırma/silme: oyun bağları, varsayılan ve sabitlenmiş profil adları birlikte güncellenir; varsayılan profil silinemez. → Görev 7 `model.rs` testleri.
4. Orijinal sürücü çalışırken ya da fare uykudayken "Kaydet ve uygula": ayar kaydedilir, yazma ertelenir/engellenir, arayüz durum şeridinde nedenini gösterir (çökme/donma yok). → Görev 4 `status_carries_last_error`.
5. Tuş ataması sol tıkı kaybettirmesin: sol tuş "devre dışı"ya ya da sol tık dışı bir işleve atanamaz; atanırken başka bir tuşta sol tık kalmalı. → Görev 5 `left_click_must_remain`, Görev 9.

---

### Görev 1: Slint iskeleti ve bellek ölçümü (K2)

**Dosyalar:** Oluştur `crates/apexpanel/build.rs`, `ui/app.slint`, `ui/pages/{mouse,keys,profiles,battery,about}.slint`, `src/ui/mod.rs`. Değiştir `crates/apexpanel/Cargo.toml`, `src/main.rs`.

**Arayüzler:**
- Üretir: `ui::run() -> i32`; Slint `AppWindow` (`in property <string> status-text`, `in property <bool> connected`); gezinme: Fare, Tuşlar, Profiller, Pil ve gösterge, Yedek ve hakkında.

- [ ] Slint 1.19 `default-features = false`, `std`, `compat-1-2`, `backend-winit`, `renderer-software`; `slint-build` fluent stili.
- [ ] `main.rs`: DPI farkındalığından sonra, arka plan mutex'inden önce `--ui` → `std::process::exit(ui::run())`.
- [ ] Tek örnek: mutex `Local\ApexPanel-Ayar`; varsa açık pencereyi öne getir.
- [ ] Ölçüm: release, pencere açık özel çalışma kümesi ≤ 50 MB, kapanınca süreç biter, exe ≤ 10 MB.
- [ ] `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`. Commit: `feat(ui): Slint ayar penceresi iskeleti`.

### Görev 2: Keşif aracında yedek denetimi (K3)

**Dosyalar:** `tools/apexprobe/src/cmds.rs` (`is_valid_backup`, `require_backup`).

- [ ] Testler: `{}`, 211'i eksik, 212'si hatalı işaretli, kısa hex reddedilir; apexprobe ve apexpanel biçimli gerçek örnekler kabul edilir.
- [ ] `is_valid_backup`: kök nesne, 211 ve 212 kayıtları 64 bayt hex ve doğru yankıyla.
- [ ] `cargo test -p apexprobe`, clippy. Commit: `fix(probe): yazmadan önce yedek içeriği de denetlenir`.

### Görev 3: Boru istemcisi ve köprü (K3)

**Dosyalar:** Oluştur `src/ui/client.rs`, `src/ui/bridge.rs`. Değiştir `src/ui/mod.rs` (yalnızca `mod` satırları).

**Arayüzler:**
- Tüketir: `ipc::{PipeRequest, PipeResponse, StatusData, PIPE_NAME}`; testlerde `pipe::spawn(name, handler) -> io::Result<PipeServer>`.
- Üretir:
  - `pub struct PipeClient` — `pub fn connect(name: &str) -> Result<PipeClient, ClientError>`; `pub fn request(&mut self, req: &PipeRequest) -> Result<PipeResponse, ClientError>`.
  - `pub enum ClientError { NoServer, Busy, Io(String), Protocol(String) }` (`Display` Türkçe: "Arka plan çalışmıyor", "Boru meşgul", …).
  - `pub struct Bridge` — `pub fn start(name: String, on_status: impl Fn(Result<StatusData, ClientError>) + Send + 'static) -> Bridge`; `pub fn send(&self, req: PipeRequest, done: impl FnOnce(Result<PipeResponse, ClientError>) + Send + 'static)`. Tek G/Ç iş parçacığı, işler sırayla; boşta her 1 sn `status`; hata olursa bir sonraki işte/yoklamada yeniden bağlanır. Geri çağrıları olay döngüsüne taşımak çağıranın işidir (`slint::invoke_from_event_loop`), böylece köprü Slint'siz test edilir. `Drop` iş parçacığını durdurur ve bekler.

- [ ] Testler (benzersiz boru adlarıyla, `pipe::spawn` sunucusuna karşı): `client_roundtrip_status`, `client_reports_missing_server` (`NoServer`), `bridge_runs_jobs_in_order`, `bridge_polls_status`, `bridge_reconnects_after_server_restart`.
- [ ] Uygulama: `OpenOptions::new().read(true).write(true).open(name)`; `ERROR_PIPE_BUSY` → `WaitNamedPipeW` 2 sn; satır okuma `pipe::read_line` ile.
- [ ] Testler, clippy. Commit: `feat(ui): boru istemcisi ve köprü`.

### Görev 4: Tepsiden açma ve son hata (K3)

**Dosyalar:** `src/hub.rs`, `src/tray.rs`, `src/ipc.rs`.

**Arayüzler:**
- Üretir: `StatusData.last_error: Option<String>` (son aygıt/yazma hatası, başarılı bir uygulamadan sonra `None`); `tray::MenuChoice::Settings` ("Ayarlar…", menünün en üstünde).
- Hub, `current_exe` ile `--ui` sürecini başlatır (`std::process::Command`, pencere yok bayrağı gerekmez); çocuk süreç hâlâ çalışıyorsa yenisini başlatmaz (ikinci kopyayı UI'nin tek örnek denetimi de durdurur).

- [ ] Testler: `decode_cmd` için `Settings`; `status_carries_last_error` (hub'ın `AppEvent::Error` sonrası `status_data().last_error` dolu, başarılı uygulamadan sonra boş).
- [ ] Tepsi: `WM_LBUTTONUP` (sol tık) ve menüdeki "Ayarlar…" pencereyi açar; sağ tık menüsü değişmeden kalır.
- [ ] Testler, clippy. Commit: `feat(app): tepsiden ayar penceresini açma, durumda son hata`.

### Görev 5: Tuş matrisi protokolü (K1)

(Araştırma sonucuna göre aşağıda doldurulur: bkz. "Tuş matrisi bulguları".)

### Görev 6: Fare sayfası (K2)

**Dosyalar:** `ui/pages/mouse.slint`, `src/ui/mod.rs`, `src/ui/model.rs`.

**Arayüzler:**
- Tüketir: `Bridge` (Görev 3), `Config`/`Profile` (`config.rs`).
- Üretir (`model.rs`): `pub struct EditState { pub cfg: Config, pub selected: String, pub dirty: bool }`; `pub fn add_stage(p: &mut Profile) -> Result<(), String>` (en fazla 8, yeni değer son kademe + 400 kırpılmış), `pub fn remove_stage(p: &mut Profile, i: usize) -> Result<(), String>` (en az 1; `active_stage` geçerli kalır), `pub fn set_stage(p: &mut Profile, i: usize, dpi: u32)` (50'ye yuvarla, 50..=42000).

- [ ] Sayfa: düzenlenen profil seçici; DPI kademeleri (her kademe kaydırıcı + sayı kutusu, ekle/sil, etkin kademe seçimi); tarama hızı (açılır liste, Hz); debounce (ms); kaldırma mesafesi; açı yakalama (anahtar). Değer aralıkları "Fare ayar seçenekleri bulguları" bölümündeki gibi. Alt çubuk: "Kaydet ve uygula", "Geri al", "Fareden oku" (`read_mouse` → seçili profile doldurur, `dirty`).
- [ ] Açılışta `get_config`; kaydetmede `set_config` ve dönen `warnings` gösterilir; dönen `config` yerel kopyanın yerini alır.
- [ ] Testler (`model.rs`): `add_stage_caps_at_eight`, `remove_stage_keeps_active_valid`, `set_stage_rounds_and_clamps`. Elle: release pencerede değer değiştir → kaydet → `apexprobe` ile değil tepsi/OSD ile ya da `read_mouse` ile doğrula.
- [ ] Testler, clippy, pencere açık bellek yeniden ölçülür. Commit: `feat(ui): fare ayarları sayfası`.

### Görev 7: Profiller ve oyun bağları (K2)

**Dosyalar:** `ui/pages/profiles.slint`, `src/ui/model.rs`, `src/ui/filedlg.rs`, `src/ui/mod.rs`.

**Arayüzler:**
- Üretir (`model.rs`): `pub fn create_profile(cfg: &mut Config, name: &str, from: Option<&str>) -> Result<(), String>` (ad boş/yinelenen olamaz, 1–32 karakter; `from` verilirse kopya, yoksa `Profile::default()`), `pub fn rename_profile(cfg: &mut Config, old: &str, new: &str) -> Result<(), String>` (oyun bağları, `default_profile`, `pinned_profile` güncellenir), `pub fn delete_profile(cfg: &mut Config, name: &str) -> Result<usize, String>` (varsayılan silinemez; bağlı oyunlar silinir, sayısı döner; sabitlenmişse sabitleme kalkar), `pub fn bind_game(cfg: &mut Config, exe_path: &str, profile: &str) -> Result<(), String>` (yalnızca dosya adı saklanır, küçük/büyük harf duyarsız yinelenen bağ güncellenir), `pub fn unbind_game(cfg: &mut Config, exe: &str)`.
- `filedlg::pick_exe(owner: Option<HWND>) -> Option<String>` (`GetOpenFileNameW`, süzgeç "Programlar (*.exe)").

- [ ] Sayfa: profil listesi (oluştur, kopyala, yeniden adlandır, sil — silmede onay; varsayılan yap; sabitle/sabitlemeyi kaldır `pin`; "Şimdi uygula" `apply_profile`); oyun bağları tablosu (exe → profil açılır listesi, "Gözat…", elle ad yazma, kaldır); geçiş gecikmesi (`switch-delay-ms`, 300–10000).
- [ ] Testler: `rename_updates_games_default_and_pin`, `delete_default_refused`, `delete_removes_bound_games_and_pin`, `create_rejects_duplicate_and_empty`, `bind_game_stores_file_name_case_insensitive`.
- [ ] Testler, clippy. Commit: `feat(ui): profiller ve oyun bağları`.

### Görev 8: Pil, gösterge, yedek ve hakkında (K3)

**Dosyalar:** `ui/pages/battery.slint`, `ui/pages/about.slint`, `src/ui/mod.rs`.

- [ ] Pil: bildirim açık/kapalı, eşik listesi (1–100, ekle/sil, en fazla 4). Gösterge: açık/kapalı, süre (500–5000 ms), konum (alt orta, üst orta, orta). Açılışta başlat anahtarı (`autostart`).
- [ ] Yedek ve hakkında: yedek dosyasının yolu ve tarihi (`backup-path`), "Yedekten geri yükle" (onay penceresi: "Farenin ayarları yedekteki hâline döner"; `restore_backup`, sonucu göster); sürüm; arka plan durumu; arka plan çalışmıyorsa "Arka planı başlat" (`current_exe` argümansız).
- [ ] Durum şeridi: bağlı/uyuyor/bağlı değil, pil %, etkin profil, sürücü çakışması uyarısı, `last_error`.
- [ ] Testler, clippy. Commit: `feat(ui): pil, gösterge ve yedek sayfaları`.

### Görev 9: Tuşlar sayfası (K2)

(Görev 5'in bulgularıyla doldurulur.)

### Görev 10: Kablolu farede yazma (K2)

**Dosyalar:** `crates/apexpanel/src/device/mouse.rs` (`WiredLink`), `src/device/mod.rs`, `tools/apexprobe/src/cmds.rs`.

- [ ] Keşif: `apexprobe --kablolu` ile 211/212/208 okuma; `--yaz` ile değişikliksiz geri yazma, sonra debounce değişimi ve geri okuma; sonuç `docs/captures/wired-probe.txt`.
- [ ] Sonuç olumluysa `WiredLink::writable` → `true`, yazma yolu kablosuzla aynı kapılardan geçer (yedek, sürücü denetimi, geri okuma); kablolu tarama hızı 8000'e kadar mı doğrulanır, değilse kırpma.
- [ ] Testler: `wired_write_goes_through_same_gates` (sahte bağlantıyla).
- [ ] Testler, clippy. Commit: `feat(app): kablolu farede yazma`.

### Görev 11: Ölçüm, belgeler, inceleme

- [ ] Release ölçümü: arka plan boşta özel çalışma kümesi ve CPU; pencere açık (her sayfa gezildikten sonra) özel çalışma kümesi; kapanınca sürecin bittiği; exe boyutu.
- [ ] `docs/ROADMAP.md` (Faz 3 sonucu), `docs/protocol.md` (tuş matrisi, kablolu), bu plan.
- [ ] Tüm dal incelemesi; bulgular düzeltilir.
- [ ] Elle test listesi ana oturuma; `master`'a birleştirme.
