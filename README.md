# ApexPanel

Ajazz AJ159 APEX fare ve 128×128 ekranlı şarj standı için hafif, resmî olmayan bir Windows sürücüsü (Rust + Slint).
Orijinal programın yerine geçer: arka planda ~1,3 MB bellekle çalışır, ayar penceresi yalnızca açıldığında yüklenir.

## Özellikler

- Tepsi simgesi, pil uyarısı, DPI değişiminde ekran bildirimi (OSD)
- Fare ayarları: DPI kademeleri, tarama hızı, debounce, kaldırma mesafesi, açı yakalama, uyku süresi
- Tuş ataması (6 tuş; fare, tekerlek, DPI, klavye kısayolları, medya)
- Profiller ve oyuna göre otomatik profil geçişi
- Stand ekranı: sürükle-bırak tasarım, resim, GIF, isteğe bağlı canlı pano, saat eşitleme
- İlk yazmadan önce fare ayarlarının yedeği; yedekten geri yükleme

## Kurulum

1. [Releases](https://github.com/audrq/ApexPanel/releases) sayfasından `ApexPanel-Kurulum.exe` dosyasını indirin ve çalıştırın.
2. Windows SmartScreen uyarırsa **Ek bilgi > Yine de çalıştır** seçin.

Program `%LOCALAPPDATA%\Programs\ApexPanel` içine kurulur ve Windows açılışında başlar.
Kaldırmak için Windows **Ayarlar > Uygulamalar** içinde ApexPanel'i kaldırın. Ayrıntılar: [tools/paket/KULLANIM.md](tools/paket/KULLANIM.md).

## Bilmeniz gerekenler

- Orijinal Ajazz programı açıkken ApexPanel cihaza yazmaz; ikisini aynı anda kullanmayın.
- Stand ekranına gönderilen görüntü cihazın flash belleğine yazılır ve geri okunamaz; yeni gönderim eskisini kalıcı olarak siler.
- Bu proje Ajazz ile bağlantılı değildir; kendi sorumluluğunuzda kullanın.

## Derleme

```powershell
cargo build --release
```

Protokol notları: [docs/protocol.md](docs/protocol.md) · Yol haritası: [docs/ROADMAP.md](docs/ROADMAP.md)
