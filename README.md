# ApexPanel

Ajazz AJ159 APEX fare ve 128×128 ekranlı şarj standı için hafif, resmî olmayan bir Windows ayar programı (Rust + Slint).
Orijinal Ajazz programının yerine geçer: arka planda @@HUB@@ bellekle çalışır, ayar penceresi yalnızca açıldığında yüklenir.

## Ekran görüntüleri

|  |  |
|:---:|:---:|
| ![Genel bakış sayfası](docs/ekran/genel-bakis.png) | ![Fare sayfası](docs/ekran/fare.png) |
| **Genel bakış** — pil, DPI düzeyleri, profiller ve bağlantı durumu. | **Fare** — Hassasiyet (DPI) düzeyleri ve tepki ayarları. |
| ![Profiller sayfası](docs/ekran/profiller.png) | ![Ekran sayfası](docs/ekran/ekran.png) |
| **Profiller** — profil çipleri, ayrıntılar ve oyuna göre geçiş. | **Ekran** — şarj standının ekranına resim ya da GIF gönderme. |

## Özellikler

- **Genel bakış**: pil, geçerli DPI düzeyi, profiller ve bağlantı durumu tek sayfada.
- **Fare**: **Hassasiyet (DPI)** düzeyleri (en fazla 8), **Güncelleme hızı (Hz)**, **Tıklama gecikmesi**, **Kaldırma yüksekliği**, **Düz çizgi desteği** ve **Boşta uyku süresi (2.4G)**.
- **Tuşlar**: 6 tuşun işlevi — Devre dışı, Fare tuşu, Tekerlek, DPI, Klavye, Medya ve Windows.
- **Profiller**: profiller, **Her zaman bu profili kullan**, **Hiçbir bağlı program açık değilken varsayılan olsun** ve **Program ekle…** ile oyuna göre profil geçişi.
- **Ekran**: şarj standının 128×128 ekranına resim ya da GIF gönderin. **Üstüne bilgi ekle** ile Pil %, Pil çubuğu, DPI, Profil, Tarih ve Yazı eklenir; Yuva 1–5 seçilip **Standa gönder** ile yollanır. **Gelişmiş…** penceresinde **Standın saatini bilgisayarla eşitle**, **Resmi kendiliğinden güncelle** ve **Standdaki her şeyi sil** bulunur.
- **Bildirimler**: pil uyarıları (**Uyarı seviyeleri**) ve **DPI göstergesi**.
- **Uygulama**: Windows açılınca başlat, Arka plan hizmeti, yedekten geri yükleme ve sürüm bilgisi.
- Tepsi simgesi: pil uyarısı ve DPI göstergesi arka planda çalışır; ayar penceresi tepsi simgesine sol tık yapınca ya da sağ tık menüsündeki **Ayarlar…** ile açılır.
- İlk yazmadan önce fare ayarlarının yedeği alınır; **Yedekten geri yükle** ile geri dönülebilir.

## Kurulum

1. [Releases](https://github.com/audrq/ApexPanel/releases) sayfasından `ApexPanel-Kurulum.exe` dosyasını indirin ve çalıştırın.
2. Windows SmartScreen uyarırsa **Ek bilgi > Yine de çalıştır** seçin.
3. Kurulum sihirbazındaki adımları izleyin:
   - **Hoş geldiniz**: **İleri**'yi seçin. Orijinal Ajazz programı açıksa uyarı verilir; arka plan süreci açık kalmışsa **Programı kapat** düğmesi gösterilir.
   - **Kurulum seçenekleri**: **Windows açılınca başlat** (varsayılan açık), **Başlat menüsüne kısayol ekle** (varsayılan açık), **Masaüstüne kısayol ekle** (varsayılan kapalı) ve kurulum klasörü gösterilir. **Kur** ile devam edin.
   - **Kuruluyor…** ilerlemeyi gösterir. **Kurulum tamamlandı** sayfasında **Bitir**'e bastığınızda **ApexPanel ayarlarını şimdi aç** açıksa ayar penceresi de açılır.

Yönetici izni gerekmez; program yalnızca bu Windows kullanıcısı için `%LOCALAPPDATA%\Programs\ApexPanel` klasörüne kurulur. Güncelleme için yeni sürümün kurulum dosyasını çalıştırmak yeterlidir: sihirbaz **ApexPanel'i güncelle** başlığıyla sürüm bilgisini gösterir, ayarlarınız ve seçimleriniz korunur.

Kaldırmak için Windows **Ayarlar > Uygulamalar** içinde ApexPanel'i kaldırın. Açılan kaldırma sihirbazında **Ayarlarımı ve yedeği de sil** anahtarını açmadıkça ayarlarınız ve yedekleriniz korunur. Ayrıntılar: [tools/paket/KULLANIM.md](tools/paket/KULLANIM.md).

## Bilmeniz gerekenler

- Orijinal Ajazz programı açıkken ApexPanel cihaza yazmaz; ikisini aynı anda kullanmayın.
- Stand ekranına gönderilen görüntü cihazın flash belleğine yazılır ve geri okunamaz; yeni gönderim eskisini kalıcı olarak siler.
- Bu proje Ajazz ile bağlantılı değildir; kendi sorumluluğunuzda kullanın.

## Derleme

```powershell
cargo build --release
```

Protokol notları: [docs/protocol.md](docs/protocol.md) · Yol haritası: [docs/ROADMAP.md](docs/ROADMAP.md)
