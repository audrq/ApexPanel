# ApexPanel

Ajazz AJ159 APEX fare ve 128×128 ekranlı şarj standı için hafif, resmî olmayan bir Windows ayar programı (Rust + Slint).
Orijinal Ajazz programının yerine geçer: arka planda yaklaşık 2 MB bellekle çalışır, ayar penceresi yalnızca açıldığında yüklenir.

## Ekran görüntüleri

|  |  |
|:---:|:---:|
| ![Genel bakış sayfası](docs/ekran/genel-bakis.png) | ![Fare sayfası](docs/ekran/fare.png) |
| **Genel bakış** — pil, DPI düzeyleri, profiller ve bağlantı durumu. | **Fare** — Hassasiyet (DPI) düzeyleri ve tepki ayarları. |
| ![Profiller sayfası](docs/ekran/profiller.png) | ![Ekran sayfası](docs/ekran/ekran.png) |
| **Profiller** — profil çipleri, ayrıntılar ve oyuna göre geçiş. | **Ekran** — şarj standının ekranına resim ya da GIF gönderme. |

## Özellikler

- **Genel bakış**: Pil, DPI düzeyleri, profiller ve bağlantı durumu.
- **Fare**: Hassasiyet düzeyleri ve tepki ayarları.
- **Tuşlar**: Altı tuşun işlevi ve klavye atamaları.
- **Profiller**: Profil düzenleme ve oyuna göre geçiş.
- **Ekran**: Şarj standının ekranına resim ya da GIF gönderme; resmi kaydırma ve yakınlaştırma, üstüne bilgi ekleme, GIF akıcılığı seçimi ve standdaki 5 yuva + GIF görünümü.
- **Bildirimler**: Pil uyarıları ve DPI göstergesi.
- **Uygulama**: Başlatma, arka plan hizmeti, yedekten geri yükleme ve kaldırma.
- Tepsi simgesi: pil uyarısı ve DPI göstergesi arka planda çalışır; ayar penceresi tepsi simgesine sol tıkla ya da sağ tık menüsündeki Ayarlar… ile açılır.
- İlk yazmadan önce fare ayarlarının yedeği alınır; Yedekten geri yükle… ile geri dönülebilir.

## Kurulum

1. [Releases](https://github.com/audrq/ApexPanel/releases) sayfasından `ApexPanel-Kurulum.exe` dosyasını indirin ve çalıştırın.
2. Windows SmartScreen uyarırsa **Ek bilgi > Yine de çalıştır** seçin.
3. Kurulum sihirbazındaki adımları izleyin:
   - **Hoş geldiniz**: **İleri**'yi seçin. Orijinal Ajazz programı açıksa uyarı verilir; arka plan süreci açık kalmışsa **Programı kapat** düğmesi gösterilir.
   - **Kurulum seçenekleri**: **Windows açılınca başlat** (varsayılan açık), **Başlat menüsüne kısayol ekle** (varsayılan açık), **Masaüstüne kısayol ekle** (varsayılan kapalı) ve kurulum klasörü gösterilir. **Kur** ile devam edin.
   - **Kuruluyor…** ilerlemeyi gösterir. **Kurulum tamamlandı** sayfasında **Bitir**'e bastığınızda **ApexPanel ayarlarını şimdi aç** açıksa ayar penceresi de açılır.

Yönetici izni gerekmez; program yalnızca bu Windows kullanıcısı için `%LOCALAPPDATA%\Programs\ApexPanel` klasörüne kurulur. Güncelleme için yeni sürümün kurulum dosyasını çalıştırmak yeterlidir: sihirbaz **ApexPanel'i güncelle** başlığıyla sürüm bilgisini gösterir, ayarlarınız ve seçimleriniz korunur.

Kaldırmak için **Uygulama** sayfasındaki **ApexPanel'i kaldır** satırındaki **Kaldır…** düğmesini ya da Windows **Ayarlar > Uygulamalar** içindeki kaldırmayı kullanın. Açılan kaldırma sihirbazında **Ayarlarımı ve yedeği de sil** anahtarını açmadıkça ayarlarınız ve yedekleriniz korunur. Ayrıntılar: [tools/paket/KULLANIM.md](tools/paket/KULLANIM.md).

## Bilmeniz gerekenler

- Orijinal Ajazz programı açıkken ApexPanel cihaza yazmaz; ikisini aynı anda kullanmayın.
- Stand ekranına gönderilen görüntü cihazın flash belleğine yazılır ve geri okunamaz; yeni gönderim eskisini kalıcı olarak siler.
- Bu proje Ajazz ile bağlantılı değildir; kendi sorumluluğunuzda kullanın.

## Derleme

```powershell
cargo build --release
```

Protokol notları: [docs/protocol.md](docs/protocol.md) · Yol haritası: [docs/ROADMAP.md](docs/ROADMAP.md)
