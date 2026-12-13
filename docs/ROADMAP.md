# ApexPanel yol haritası

Tasarım: [docs/superpowers/specs/2026-12-13-apexpanel-design.md](superpowers/specs/2026-12-13-apexpanel-design.md)
Her faz kendi sohbetinde yürür (`Faz N: <ad>`). Her fazın planı `docs/superpowers/plans/` altında olur.

| Faz | Ad | İçerik | Durum |
|---|---|---|---|
| 1 | Protokol ve çekirdek | Rust kurulumu, workspace, paket/sağlama/güvenlik katmanı, HID erişimi, `apexprobe` keşif aracı, yalnızca okuma ile protokol doğrulama, ayar yedeği | Tamamlandı (2026-12-13) |
| 2 | Arka plan parçası | Ayar yazma, tepsi simgesi, pil uyarısı, DPI göstergesi, oyuna göre profil, Windows açılışı, orijinal program algılama | Plan yazılacak |
| 3 | Ayar penceresi | Slint arayüzü (`--ui`), boru ile arka plana bağlantı, DPI/tarama hızı/tuş/debounce/uyku/kaldırma mesafesi, profil ve oyun bağlama ekranları | Bekliyor |
| 4 | Stand ekranı | Ortak çizim crate'i, resim/GIF yükleme, canlı pano ve sürükle-bırak düzenleyici, önizleme, saat eşitleme | Bekliyor |
| 5 | Son rötuş ve ölçüm | RAM/CPU/boyut ölçümleri, tüm dal incelemesi, sürüm paketi | Bekliyor |

**Faz 1 sonucu:** Röle akışı çözüldü (orijinal programın trafiği Frida ile kaydedildi). Pil F7 durumunun `[2]` baytından okunuyor, DPI bildirimi MI_01 COL04'te var. Ayrıntılar [protocol.md](protocol.md). Faz 2 planı bu bulgulara göre yazılır.

Faz 2'den 4'e kadar olan fazların ayrıntılı planları, Faz 1'de doğrulanan protokole göre yazılır.
