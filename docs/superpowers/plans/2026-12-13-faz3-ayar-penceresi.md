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
| 3 Boru istemcisi + köprü | K3 | muhendis | 1'den sonra; 5 ile paralel |
| 4 Tepsiden açma + `last_error` | K3 | muhendis | 3 ile paralel |
| 5 Tuş matrisi protokolü (okuma, keşif, yazma) | K1 | kidemli-muhendis (5 saatlik kota %60'ı geçtiği için opus yerine), inceleme `agy gemini-4-neon-xhigh` | 3 ile paralel |
| 6 Fare sayfası + uyku süresi | K2 | kidemli-muhendis | 5'ten sonra (config.rs/mouse.rs ortak) |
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

### Fare ayar seçenekleri bulguları (orijinal JS, 2026-12-13)

- Debounce kaydırıcısı 2–10 ms, adım 1 (`_l.deBounceUiMin:2`, üst 10); 83 `[10]`'a doğrudan yazılır.
- Kaldırma mesafesi üç seçenek: 0 Düşük, 1 Orta (varsayılan), 2 Yüksek (`Silentheight3`); 83 `[52]`.
- Açı yakalama 83 `[53]` 0/1. "Dalgalanma düzeltmesi" (smooth) 83 `[12]` bit 2.
- Uyku: farede saniye girilir; 2.4G `[44..46]` u16 LE (0–3600 s, 0 = uyumaz), Bluetooth `[40..42]`; derin uyku alanları 0. v1'de yalnızca 2.4G uyku süresi sunulur.
- Tarama hızı: kablolu 125–1000 Hz, 2.4G 125–8000 Hz.
- XY hassasiyeti bu farede arayüzde gizli (`banXY`); sunulmaz.

### Tuş matrisi bulguları (orijinal JS, 2026-12-13; cihazda doğrulanacak)

- 208 GET: `[0]=0xD0`, `[1]` yuva; tek istek, cevap 64 bayt = 16 × 4 baytlık giriş, yankısız.
- Varsayılan matris (`sra`): 0 `01 00 F0 00` sol, 1 `01 00 F1 00` sağ, 2 `01 00 F2 00` orta, 3 `01 00 F4 00` ileri, 4 `01 00 F3 00` geri, 5 `14 00 00 00` DPI döngüsü (DPI tuşu), 6–11 boş, 12 `01 00 F9 01`, 13 `01 00 F9 FF`, 14 `01 00 F5 01`, 15 `01 00 F5 FF` (tekerlek girişleri; arayüzde gösterilmez, yazılmaz).
- 80 SET: `[1]` yuva, `[2]` giriş indeksi, `[8..12]` 4 baytlık kod; bir pakette bir tuş. BIT7, röle.
- Kodlar: `[0,0,0,0]` devre dışı; `[1,0,F0..F4,0]` fare tuşları (sol, sağ, orta, geri F3, ileri F4); `[1,0,F5,01]` / `[1,0,F5,FF]` tekerlek yukarı/aşağı; `[20,0,n,0]` DPI: 0 döngü, 1 artır, 2 azalt, 4 geçici (sniper); `[0,mod,k1,k2]` klavye: mod bir değiştiricinin HID kodu (0 yok, 224 Ctrl, 225 Shift, 226 Alt, 227 Win), k1/k2 HID kullanım kodları (ör. Win+E = `[0,0,227,8]`); `[3,lo,hi,0]` tüketici (medya) kodu u16 LE: önceki 182, sonraki 181, durdur 183, oynat/duraklat 205, sessiz 226, ses− 234, ses+ 233, hesap makinesi 0x192, posta 0x18A, bilgisayarım 0x194, ara 0x221, giriş 0x223, geri 0x224, yenile 0x227, parlaklık− 112, parlaklık+ 111.
- Kapsam dışı: makro `[9,..]`, ateşleme `[11,..]`, yerleşik profil işlevleri `[8,..]` (programın profilleriyle çakışır), Fn katmanı (209 `FF FF`: bu farede yok).

### Görev 5: Tuş matrisi protokolü (K1)

**Dosyalar:** Oluştur `crates/apex-proto/src/keys.rs`, `crates/apexpanel/src/device/keys.rs`. Değiştir `apex-proto/src/{lib.rs,safety.rs}` (80'i `WRITE_ALLOWED`'a ekle), `apexpanel/src/config.rs` (`Profile.keys`), `device/{mod.rs,mouse.rs,backup.rs}`, `ipc.rs`, `hub.rs` (yalnızca `on_pipe`), `tools/apexprobe/src/cmds.rs` (keşif alt komutları), `docs/protocol.md`.

**Arayüzler:**
- Üretir (`apex_proto::keys`): `pub enum KeyAction { Disabled, Mouse(MouseButton), WheelUp, WheelDown, Dpi(DpiFn), Key { modifier: u8, key: u8, key2: u8 }, Consumer(u16), Raw([u8; 4]) }`; `MouseButton { Left, Right, Middle, Back, Forward }`; `DpiFn { Loop, Up, Down, Sniper }`; `impl KeyAction { pub fn from_bytes(b: [u8; 4]) -> KeyAction; pub fn to_bytes(&self) -> [u8; 4] }` (gidiş-dönüş kayıpsız; tanınmayan → `Raw`); `pub const USER_KEYS: usize = 6` (indeks 0–5); `pub fn build_get_keymatrix(slot: u8) -> Packet`, `pub fn build_set_key(slot: u8, index: u8, code: [u8; 4]) -> Result<Packet, ProtoError>` (indeks < 16).
- `config::Profile.keys: Vec<String>` — `#[serde(default)]`, boş = tuşlara dokunma; doluysa tam 6 eleman, her biri `"01 00 F0 00"` biçiminde hex. `sanitize`: hatalı uzunluk/hex → alan boşaltılır ve uyarı; sol tık (`01 00 F0 00`) hiçbir girişte yoksa alan boşaltılır ve uyarı ("Sol tık atanmamış; tuş atamaları uygulanmadı").
- `ipc::PipeRequest::ReadKeys` → cevap `{"keys": ["01 00 F0 00", …]}` (etkin yuvanın 16 girişinin ilk 6'sı).
- Aygıt: profil uygulanırken `keys` doluysa önce 208 okunur, yalnızca farklı girişler 80 ile yazılır, sonra 208 yeniden okunup her giriş doğrulanır (uyuşmazsa `MouseError` → `AppEvent::Error`). Yedekten geri yükleme 208 kaydındaki ilk 6 girişi de geri yazar.
- Düzeltme turu: `keys` alanı boş bir profil uygulanırken hedef yuvanın yedekte geçerli bir özgün matrisi (`208` / `208_p1`) varsa ilk 6 giriş o matrise döndürülür (yalnızca farklılar yazılır, aynı doğrulamalarla; yuva 1'i paylaşan profillerin atamaları birbirine sızmasın); yedekte o yuvanın kaydı yoksa tuşlara dokunulmaz. Yedekte kaydı olmayan yuvanın özgün matrisi, ilk tuş yazımından önce doğrulanmış 208 okumasıyla yedeğe eklenir; eklenemezse yazılmaz.
- İkinci düzeltme turu (Y6): tuşsuz profil yuvayı yedekteki özgün matrise YALNIZCA ApexPanel o yuvaya daha önce tuş yazdıysa döndürür; yazılan yuvalar yedeğin kökündeki `"tus_yazilan_yuvalar": [..]` listesinde tutulur (ilk tuş yazımında eklenir, özgün kayıtlar değişmez, yedekten geri yüklemede boşaltılır); böylece kullanıcının ApexPanel kapalıyken AJAZZ yazılımıyla yaptığı değişiklikler sessizce geri alınmaz.

- [ ] **Keşif (önce, yalnızca okuma):** `apexprobe keys [--yuva N]` → 208'i yuva 0 ve 1 için oku, 16 girişi çözülmüş adlarla bas. Gerçek cihazda çalıştır, `docs/captures/keymatrix.txt`'ye kaydet. Orijinal sürücü kapalı olmalı.
- [ ] **Keşif (yazma, `--yaz` ve geçerli yedek şart):** `apexprobe set-key --yuva 0 --indeks 3 --kod "01 00 F4 00"` (değişikliksiz geri yazma) → geri oku; sonra indeks 3'e `01 00 F3 00` yaz, geri oku, eski değere geri yaz, geri oku. Sonuç `docs/captures/keymatrix.txt`'ye. 80 `[1]`'in yok sayılıp etkin yuvaya mı yazıldığı (84 gibi) da denenir. Beklenmeyen bir sonuçta dur ve raporla.
- [ ] Testler (`apex-proto`): `keyaction_roundtrip_all_variants`, `default_matrix_decodes_to_expected_names`, `unknown_code_is_raw`, `set_key_packet_layout` (`[0]=0x50`, `[1]` yuva, `[2]` indeks, `[7]` BIT7, `[8..12]` kod), `set_key_index_out_of_range`, `keymatrix_write_allowed_and_blocklist_untouched`.
- [ ] Testler (`apexpanel`): `keys_sanitize_rejects_bad_hex_and_length`, `left_click_must_remain`, `apply_keys_writes_only_changed_entries`, `apply_keys_verifies_by_readback` (sahte fare yazmayı yok sayınca hata), `restore_backup_restores_keys`, `read_keys_pipe_shape`.
- [ ] `docs/protocol.md`: tuş matrisi bölümü (doğrulanan/doğrulanmayan etiketleriyle).
- [ ] Testler, clippy. Commit: `feat(proto,app): tuş matrisi okuma ve doğrulamalı yazma`.

### Görev 6: Fare sayfası (K2)

**Dosyalar:** `ui/pages/mouse.slint`, `src/ui/mod.rs`, `src/ui/model.rs`; uyku için `config.rs` (`Profile.sleep_s: Option<u16>`, `None` = dokunma, 0–3600), `device/mouse.rs` (`Want`/`diff0`: 83 `[44..46]`, geri okumayla).

**Arayüzler:**
- Tüketir: `Bridge` (Görev 3), `Config`/`Profile` (`config.rs`).
- Üretir (`model.rs`): `pub struct EditState { pub cfg: Config, pub selected: String, pub dirty: bool }`; `pub fn add_stage(p: &mut Profile) -> Result<(), String>` (en fazla 8, yeni değer son kademe + 400 kırpılmış), `pub fn remove_stage(p: &mut Profile, i: usize) -> Result<(), String>` (en az 1; `active_stage` geçerli kalır), `pub fn set_stage(p: &mut Profile, i: usize, dpi: u32)` (50'ye yuvarla, 50..=42000).

- [ ] Sayfa: düzenlenen profil seçici; DPI kademeleri (her kademe kaydırıcı + sayı kutusu, ekle/sil, etkin kademe seçimi); tarama hızı (açılır liste, Hz); debounce (2–10 ms); kaldırma mesafesi (Düşük/Orta/Yüksek = 0/1/2); açı yakalama (anahtar); uyku süresi (2.4G, saniye, 0 = uyumaz). Değer aralıkları "Fare ayar seçenekleri bulguları" bölümündeki gibi. Alt çubuk: "Kaydet ve uygula", "Geri al", "Fareden oku" (`read_mouse` → seçili profile doldurur, `dirty`).
- [ ] Açılışta `get_config`; kaydetmede `set_config` ve dönen `warnings` gösterilir; dönen `config` yerel kopyanın yerini alır.
- [ ] Testler (`model.rs`): `sleep_written_and_verified` (mouse.rs, sahte fare), `add_stage_caps_at_eight`, `remove_stage_keeps_active_valid`, `set_stage_rounds_and_clamps`. Elle: release pencerede değer değiştir → kaydet → `apexprobe` ile değil tepsi/OSD ile ya da `read_mouse` ile doğrula.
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
