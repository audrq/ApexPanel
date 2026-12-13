# Faz 1: Protokol ve çekirdek — Uygulama planı

> **Ajanlar için:** GEREKLİ ALT BECERİ: superpowers:subagent-driven-development (önerilen) ya da superpowers:executing-plans. Adımlar `- [ ]` ile izlenir. Görev dağıtımı kullanıcının genel CLAUDE.md'sindeki sınıflara göre yapılır; elemanlar commit atmaz, commit'i ana oturum atar.

**Hedef:** Gerçek cihazla konuşabilen, yalnızca okuma yapan güvenli bir protokol çekirdeği ve keşif aracı kurmak; tasarımdaki protokol bilinmeyenlerinin okumayla çözülebilenlerini çözüp `docs/protocol.md`'ye yazmak ve farenin mevcut ayarlarını yedeklemek.

**Mimari:** Cargo workspace. `apex-proto` saf Rust (G/Ç yok): paket, sağlama, komut sabitleri, güvenlik süzgeci, cevap çözücüler — tamamen birim testli. `apex-hid` HID erişimi (`hidapi` crate) ve orijinal program algılama. `apexprobe` keşif için komut satırı aracı. Sonraki fazlarda `apexpanel` exe'si bu crate'leri kullanır.

**Teknoloji:** Rust stable (MSVC), `hidapi` 2.x (`windows-native` özelliği), `clap` 4, `serde`/`serde_json`, `sysinfo` ya da `windows` crate (süreç listesi), `chrono`.

**Tasarım:** [docs/superpowers/specs/2026-12-13-apexpanel-design.md](../specs/2026-12-13-apexpanel-design.md) · Protokol notları: [docs/protocol.md](../../protocol.md)

## Genel kısıtlar

- Bu fazda cihaza **yalnızca okuma** komutu gider: `cmd & 0x80 != 0` ve yasak listede değil. SET komutu gönderen kod yolu bu fazda yazılmaz.
- Yasak liste (her modda): `0, 1, 2, 44, 48, 49, 64, 65, 67, 68, 127, 172, 176, 177, 192, 193, 195, 196`. `0xFE` (254) salt-okuma modunda da engelli.
- Orijinal sürücü süreçleri (`AJAZZ Driver（R）.exe`, `iot_driver.exe`) çalışıyorsa cihaz açılmaz, araç hata verip çıkar.
- Cihazlar: VID `0x3151`; PID `0x5007` → `DeviceKind::Dongle`, PID `0x4026` → `DeviceKind::WiredMouse`; yalnızca `usage_page == 0xFF00 && usage == 2` arayüzü.
- Paket yükü 64 bayt; HID'e report id `0` önekiyle 65 bayt gider.
- Yedek yolu: `%APPDATA%\ApexPanel\backup-YYYYMMDD-HHMMSS.json`.
- Ağ trafiği yok; yönetici izni gerekmez.

## İnceleme odağı

1. Stand takılı ama fare kapalı/uykuda: okuma zaman aşımına düşmeli, araç takılmamalı (≤ 1 sn zaman aşımı, açık hata mesajı).
2. Hem stand hem kablolu fare takılı: `list` ikisini ayrı gösterir, komutlar `--device` ile seçilen aygıta gider.
3. Orijinal sürücü arka planda açık: hiçbir aygıt açılmadan hata.
4. Cevap tamamen sıfır ya da isteğin aynısı (cihaz anlamadı): çözücüler bunu "geçersiz cevap" olarak raporlar, sahte değer üretmez.
5. Yasak listedeki bir komutun herhangi bir yoldan (CLI argümanı dahil) gönderilmeye çalışılması: gönderim öncesi reddedilir.

---

### Görev 1: Araç zinciri ve workspace iskeleti (K4 `yardimci`)

**Dosyalar:** Oluştur: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `crates/apex-proto/{Cargo.toml,src/lib.rs}`, `crates/apex-hid/{Cargo.toml,src/lib.rs}`, `tools/apexprobe/{Cargo.toml,src/main.rs}`

- [ ] **Adım 1:** Rust kur: `winget install --id Rustlang.Rustup -e` (kullanıcıya bir kez sorulur), sonra `rustup default stable-x86_64-pc-windows-msvc`. Kontrol: `cargo --version` sürüm basar.
- [ ] **Adım 2:** Workspace: `members = ["crates/apex-proto", "crates/apex-hid", "tools/apexprobe"]`, `resolver = "2"`, `[profile.release]` için `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`. `rust-toolchain.toml`: `channel = "stable"`. `.gitignore`: `/target`.
- [ ] **Adım 3:** `cargo build` ve `cargo test` hatasız biter.
- [ ] **Adım 4:** Commit: `chore: Rust workspace iskeleti`.

### Görev 2: `apex-proto` — paket, sağlama, güvenlik (K3 `muhendis`)

**Dosyalar:** Oluştur: `crates/apex-proto/src/{packet.rs,checksum.rs,cmd.rs,safety.rs}`; testler aynı dosyalarda `#[cfg(test)]`.

**Arayüzler (sonraki görevler bunları kullanır):**
- `pub struct Packet(pub [u8; 64]);` · `Packet::new(cmd: u8) -> Packet` · `Packet::cmd(&self) -> u8` · `Packet::to_report(&self) -> [u8; 65]` (ilk bayt 0)
- `pub enum ChecksumPos { Bit7, Bit8, None }` · `pub enum ChecksumAlgo { InvertedSum, Sum }`
- `pub fn apply_checksum(p: &mut Packet, pos: ChecksumPos, algo: ChecksumAlgo)` — `Bit7`: `p[7]` = `p[0..7]` üzerinden; `Bit8`: `p[8]` = `p[0..8]` üzerinden; `InvertedSum` = `0xFF - (toplam & 0xFF)`, `Sum` = `toplam & 0xFF`.
- `pub mod cmd` — `docs/protocol.md` fare sınıfı tablosundaki her sabit `pub const` olarak (ör. `GET_REV: u8 = 128`, `MOUSE_GET_OPTIONPARAM0: u8 = 211`), ayrıca `GET_BATTERY_CANDIDATES: [u8; 2] = [130, 131]`.
- `pub enum SafetyMode { ReadOnly }` · `pub fn check(cmd: u8, mode: SafetyMode) -> Result<(), SafetyError>` · `pub const BLOCKED: &[u8]` (Genel kısıtlardaki liste).

- [ ] **Adım 1: Başarısız testleri yaz**
```rust
#[test] fn checksum_bit7_inverted() { let mut p = Packet::new(0x8F); apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum); assert_eq!(p.0[7], 0x70); }
#[test] fn checksum_bit8_sum() { let mut p = Packet::new(0x83); p.0[1] = 0x01; apply_checksum(&mut p, ChecksumPos::Bit8, ChecksumAlgo::Sum); assert_eq!(p.0[8], 0x84); }
#[test] fn checksum_wraps() { let mut p = Packet::new(0xFF); p.0[1] = 0xFF; apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum); assert_eq!(p.0[7], 0x01); }
#[test] fn report_has_zero_id() { let r = Packet::new(0x80).to_report(); assert_eq!(r.len(), 65); assert_eq!(r[0], 0); assert_eq!(r[1], 0x80); }
#[test] fn readonly_allows_get() { assert!(check(cmd::GET_REV, SafetyMode::ReadOnly).is_ok()); assert!(check(211, SafetyMode::ReadOnly).is_ok()); }
#[test] fn readonly_rejects_set() { assert!(check(83, SafetyMode::ReadOnly).is_err()); assert!(check(37, SafetyMode::ReadOnly).is_err()); }
#[test] fn blocked_always_rejected() { for c in [0u8,1,2,44,48,49,64,65,67,68,127,172,176,177,192,193,195,196,254] { assert!(check(c, SafetyMode::ReadOnly).is_err(), "{c}"); } }
```
- [ ] **Adım 2:** `cargo test -p apex-proto` → derleme hatasıyla BAŞARISIZ.
- [ ] **Adım 3:** Arayüzleri uygula.
- [ ] **Adım 4:** `cargo test -p apex-proto` → hepsi GEÇER.
- [ ] **Adım 5:** Commit: `feat(proto): paket, sağlama ve güvenlik süzgeci`.

### Görev 3: `apex-hid` — aygıt bulma, iletişim, orijinal program algılama (K2 `kidemli-muhendis`)

**Dosyalar:** Oluştur: `crates/apex-hid/src/{device.rs,transport.rs,guard.rs}`

**Arayüzler:**
- Tüketir: `apex_proto::{Packet, safety::{check, SafetyMode}}`
- `pub enum DeviceKind { Dongle, WiredMouse }` · `pub fn classify(vid: u16, pid: u16, usage_page: u16, usage: u16) -> Option<DeviceKind>`
- `pub struct DeviceInfo { pub kind: DeviceKind, pub path: String, pub product: String }` · `pub fn list() -> Result<Vec<DeviceInfo>, HidError>`
- `pub struct Transport` · `Transport::open(info: &DeviceInfo) -> Result<Transport, HidError>` (önce `guard::original_driver_running()`; çalışıyorsa `HidError::OriginalDriverRunning`)
- `Transport::exchange(&self, p: &Packet, mode: SafetyMode, delay: Duration) -> Result<[u8; 64], HidError>` — önce `check`, sonra `send_feature_report(to_report)`, `delay`, `get_feature_report` (65 bayt tampon, report id baytı atılarak 64 bayt döner). Toplam zaman aşımı 1 sn → `HidError::Timeout`.
- `guard::original_driver_running() -> bool` — süreç adlarında `AJAZZ Driver` ile başlayan ya da `iot_driver.exe` olan var mı.

- [ ] **Adım 1: Başarısız testleri yaz:** `classify(0x3151,0x5007,0xFF00,2) == Some(Dongle)`; `classify(0x3151,0x4026,0xFF00,2) == Some(WiredMouse)`; `classify(0x3151,0x5007,0x0001,2) == None`; `classify(0x258A,0x0049,0xFF00,2) == None`. `exchange` yasak komutla çağrıldığında HID'e dokunmadan `HidError::Blocked` döner (sahte bir `FeatureIo` trait'i üzerinden test edilir: `trait FeatureIo { fn send(&self, b: &[u8]) -> Result<()>; fn recv(&self, b: &mut [u8]) -> Result<usize>; }`, `Transport` bunu sarar).
- [ ] **Adım 2:** `cargo test -p apex-hid` → BAŞARISIZ.
- [ ] **Adım 3:** Uygula.
- [ ] **Adım 4:** `cargo test -p apex-hid` → GEÇER. Ayrıca `#[ignore]` donanım testi `lists_real_dongle`: `cargo test -p apex-hid -- --ignored` stand takılıyken en az bir `Dongle` bulur.
- [ ] **Adım 5:** Commit: `feat(hid): aygıt bulma ve güvenli feature report alışverişi`.

### Görev 4: `apexprobe` keşif aracı (K3 `muhendis`)

**Dosyalar:** Oluştur: `tools/apexprobe/src/main.rs` (gerekirse `cmds.rs`)

**Arayüzler:** Tüketir: Görev 2 ve 3'ün tamamı.

Komutlar (`clap`):
- `apexprobe list` — aygıtları türü ve yoluyla yazar.
- `apexprobe get <cmd> [--device dongle|wired] [--pos bit7|bit8|none] [--algo inv|sum] [--byte i=v ...] [--delay-ms N]` — tek okuma; isteği ve cevabı onaltılık 4×16 satır basar.
- `apexprobe scan [--device ..] [--pos ..] [--algo ..]` — `cmd` modülündeki tüm GET komutlarını ve `GET_BATTERY_CANDIDATES`'ı sırayla dener (aralarında 50 ms), sonuçları `docs/captures/scan-<aygıt>-<pos>-<algo>.txt`'ye yazar.
- `apexprobe listen [--device ..] [--seconds 30]` — aynı aygıtın giriş raporlarını (input report) okuyup zaman damgasıyla basar (DPI tuşu bildirimi var mı diye).
- `apexprobe backup [--device ..]` — tüm okuma komutlarının cevaplarını `{ "tarih", "aygıt", "pos", "algo", "cevaplar": { "<cmd>": "<hex>" } }` olarak yedek yoluna yazar ve yolu basar.

- [ ] **Adım 1:** Testler: argüman ayrıştırma birim testleri (`get 211 --pos bit7 --algo inv` doğru yapıya çözülür; `get 44` gönderimden önce "yasak komut" hatası verir; `--byte 70=1` aralık dışı index'i reddeder).
- [ ] **Adım 2:** `cargo test -p apexprobe` → BAŞARISIZ. **Adım 3:** Uygula. **Adım 4:** GEÇER.
- [ ] **Adım 5:** Commit: `feat(probe): keşif aracı`.

### Görev 5: Gerçek cihazla protokol keşfi (ana oturum; cihaz bu makinede takılı)

Orijinal sürücü kapalı olmalı (araç zaten denetler). Yalnızca `apexprobe` kullanılır.

- [ ] **Adım 1:** `cargo run -p apexprobe -- list` → stand görünür.
- [ ] **Adım 2: Sağlama ve yönlendirme:** `get 128` (GET_REV) komutunu `pos ∈ {bit7, bit8, none}` × `algo ∈ {inv, sum}` için dene. Anlamlı (sıfır olmayan, isteğin kopyası olmayan) cevap veren birleşimi kaydet. Hiçbiri yanıt vermezse `--byte` ile fare yönlendirme baytı denenir (ör. 1. bayta 2); yine olmazsa dur, bulguları yaz ve Faz 1'i "yönlendirme çözülemedi" notuyla K1'e (`bas-muhendis`) devret: `iot_driver.exe` statik analizi gerekir.
- [ ] **Adım 3:** Doğru birleşimle `scan` çalıştır; `GET_BATTERY` değerini (130 mı 131 mi) cevaptaki yüzdeyi Windows'un/orijinalin gösterdiğiyle karşılaştırarak bul.
- [ ] **Adım 4:** `listen --seconds 30` sırasında kullanıcıdan DPI tuşuna birkaç kez basması istenir; DPI bildirimi gelip gelmediği ve biçimi kaydedilir.
- [ ] **Adım 5:** `MOUSE_GET_OPTIONPARAM0/1`, `GET_REPORT`, `GET_PROFILE`, `GET_DEBOUNCE`, `GET_SLEEPTIME`, `MOUSE_GET_KEYMATRIX` cevaplarını orijinal programdaki bilinen ayarlarla (DPI kademeleri `400,800,1200,1600,2400,3200`, vb.) eşleştirip bayt anlamlarını çıkar. Orijinal JS'teki ilgili çözücü fonksiyonlarla karşılaştır.
- [ ] **Adım 6:** `backup` çalıştır, dosyanın oluştuğunu doğrula.
- [ ] **Adım 7:** `docs/protocol.md`'yi güncelle: her madde "Doğrulandı (tarih)" ya da "Doğrulanamadı + neden". Tasarımdaki 5 bilinmeyenin durumunu yaz (2 ve 5 numaralılar yazma gerektirdiği için Faz 4'e kalır).
- [ ] **Adım 8:** Commit: `docs: doğrulanmış protokol ve keşif kayıtları`.

### Görev 6: Cevap çözücüleri (K3 `muhendis`)

**Dosyalar:** Oluştur: `crates/apex-proto/src/decode.rs`

**Arayüzler:** Görev 5'te doğrulanan biçimlere göre:
- `pub struct Battery { pub percent: u8, pub state: ChargeState, pub low_power: u8 }` · `pub enum ChargeState { Discharging, Charging, Full }` · `pub fn decode_battery(r: &[u8; 64]) -> Result<Battery, DecodeError>` — `[1]` yüzde (0–100 dışıysa hata), `[2]` 1→Charging, 2→Full, diğer→Discharging, `[3]` low_power (Görev 5 farklı index bulduysa onu kullan).
- `pub struct DpiStages { pub stages: Vec<u32>, pub active: u8 }` · `pub fn decode_dpi(...)` — Görev 5'te bulunan komut/bayt düzeniyle; DPI 50–42000 aralığında ve 50'nin katı değilse hata.
- `pub fn is_invalid_response(req: &Packet, r: &[u8; 64]) -> bool` — tamamı sıfır ya da isteğin aynısıysa `true`.

- [ ] **Adım 1:** Testler Görev 5'in `docs/captures/` kayıtlarındaki gerçek cevaplarla yazılır (ör. kayıttaki pil cevabı → beklenen yüzde); ayrıca tamamı sıfır cevap → `is_invalid_response == true`, yüzde 101 → hata.
- [ ] **Adım 2:** BAŞARISIZ. **Adım 3:** Uygula. **Adım 4:** `cargo test` (tüm workspace) GEÇER; `apexprobe get` çıktısı çözülmüş değeri de basar.
- [ ] **Adım 5:** Commit: `feat(proto): pil ve DPI çözücüleri`.

### Faz sonu

- [ ] `cargo test --workspace` ve `cargo clippy --workspace -- -D warnings` temiz.
- [ ] `docs/ROADMAP.md`: Faz 1 "Tamamlandı", Faz 2 "Plan yazılacak"; doğrulanan protokole göre Faz 2 planı yazılır.
- [ ] Faz dalı `main`'e birleştirilir (yerel depo).
