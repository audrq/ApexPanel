# ApexPanel Kullanımı

## Kurulum

1. `ApexPanel-Kurulum.exe` dosyasını indirip çalıştırın.
2. Windows SmartScreen uyarırsa **Ek bilgi > Yine de çalıştır** seçin.
3. Kurulum sihirbazındaki adımları izleyin:
   1. **Hoş geldiniz**: **İleri**'yi seçin. Orijinal Ajazz programı açıksa uyarı çıkar; arka plan süreci açık kalmışsa **Programı kapat** düğmesi onu kapatır (kendiliğinden kapatılmaz).
   2. **Kurulum seçenekleri**: Kurulum klasörü `%LOCALAPPDATA%\Programs\ApexPanel` olarak gösterilir (yönetici izni gerekmez, yalnızca bu Windows kullanıcısı için kurulur). Üç anahtar vardır: **Windows açılınca başlat** (varsayılan açık), **Başlat menüsüne kısayol ekle** (varsayılan açık), **Masaüstüne kısayol ekle** (varsayılan kapalı). **Kur** ile başlatın.
   3. **Kuruluyor…**: ilerleme çubuğu ve geçerli adım yazısı görünür.
   4. **Kurulum tamamlandı**: **ApexPanel ayarlarını şimdi aç** açıkken **Bitir** ayar penceresini de açar.
4. Kurulumdan sonra indirilen dosya silinebilir.

Güncelleme için yeni sürümün kurulum dosyasını çalıştırmak yeterlidir. Sihirbaz **ApexPanel'i güncelle** başlığıyla sürüm bilgisini gösterir ve seçenekleri mevcut duruma göre hazırlar; ayarlarınız korunur.

## Kaldırma

Kaldırma iki yoldan başlatılabilir: ayar penceresindeki **Uygulama** sayfasında **ApexPanel'i kaldır** satırındaki **Kaldır…** düğmesi ya da Windows **Ayarlar > Uygulamalar > Yüklü uygulamalar** içinde ApexPanel için **Kaldır**. Açılan kaldırma sihirbazında:

1. **Onay**: Program, kısayollar ve Windows açılışında başlatma kaydı silineceği, çalışan ApexPanel varsa kapatılacağı bildirilir. **Ayarlarımı ve yedeği de sil** anahtarı varsayılan olarak kapalıdır; açılırsa `%APPDATA%\ApexPanel` klasörü de silinir ve işlem geri alınamaz. **Kaldır**'a basın.
2. **Kaldırılıyor…**: ilerleme çubuğu ve geçerli adım yazısı görünür.
3. **ApexPanel kaldırıldı**: seçime göre ayar klasörünün silindiği ya da korunduğu yazar. **Kapat**'a basın.

Ayarlar silinmezse yeniden kurduğunuzda olduğu gibi geri gelir.

## Tepsi simgesi

ApexPanel, bildirim alanındaki tepsi simgesiyle arka planda çalışır.
Simgesine sol tık yapın ya da sağ tıklayıp menüde **Ayarlar…** seçeneğini seçin; ayar penceresi açılır.

## Sayfalar

Ayar penceresinin solundaki menüden yedi sayfaya geçilir. Kenar çubuğunun altında bağlantı durumu ("Bağlı" / "Bağlı değil", fare ve pil bilgisi) ve sürüm yazar.

- **Genel bakış**: Pil, geçerli DPI düzeyi ve düzey düğmeleri, profil listesi (farede etkin olan işaretlidir; tıklayınca hemen uygulanır), **Bu profile sabitle** ve bağlantı durumu (Fare, Stand ekranı, Arka plan, Orijinal Ajazz programı).
- **Fare**: **Düzenlenen profil** seçici; **Hassasiyet (DPI)** düzeyleri (en fazla 8), **Tepki** ayarları (**Güncelleme hızı (Hz)**, **Tıklama gecikmesi**, **Kaldırma yüksekliği**, **Düz çizgi desteği**, **Boşta uyku süresi (2.4G)**) ve **Ayarları fareden yeniden oku**. Değişiklikler kendiliğinden uygulanır.
- **Tuşlar**: **Düzenlenen profil** seçici, **Bu profilde tuşları değiştir** anahtarı ve **Tuş atamaları** tablosu (Sol tuş, Sağ tuş, Orta tuş, İleri yan tuş, Geri yan tuş, DPI tuşu; işlevler: Devre dışı, Fare tuşu, Tekerlek, DPI, Klavye, Medya ve Windows). Klavye seçilince değiştirici (Yok, Ctrl, Shift, Alt, Win) ile **Tuş seç** ve **+ ikinci tuş** yakalama kutuları kullanılır; **En az bir tuş Sol tık olarak kalmalı**. Sayfa sonunda **Tuşları fareden yeniden oku** vardır.
- **Profiller**: Profil çipleri; **Adını değiştir**, **Kopyala**, **Sil**, **Fareye uygula**; **Ne zaman kullanılsın?** kartında **Program ekle…**, **Hiçbir bağlı program açık değilken varsayılan olsun**, **Her zaman bu profili kullan**; kapalı **Gelişmiş** kartında **Geçiş gecikmesi**.
- **Ekran**: Üç adım — **Resim ya da GIF seç**, **Üstüne bilgi ekle** (Pil %, Pil çubuğu, DPI, Profil, Tarih, Yazı), **Yuva** 1–5 ve **Standa gönder**. Bilgi çipleri eklenince önizlemede sürüklenir ya da ok tuşlarıyla 1 px oynatılır; bir öğe seçilince **Seçili öğe** kutusunda **Boyut**, renk kareleri, **Konum** için hızlı hizalama düğmeleri (Sol üst, Sağ üst, Sol alt, Sağ alt, Ortala) ve **Kaldır** görünür. Yazı için **Yazılacak metin** kutusu açılır; resim seçilince **Sığdırma** (**Doldur** / **Tamamı**) çıkar, GIF'in tek ekranı vardır ve **GIF'e bilgi eklenmez.** Üstte **Stand bağlı** / **Stand bağlı değil** rozeti ve **Gelişmiş…** penceresi (**Standın saatini bilgisayarla eşitle**, **Resmi kendiliğinden güncelle**, **Standdaki her şeyi sil**) bulunur.
- **Bildirimler**: **Pil azalınca bildir** ve **Uyarı seviyeleri** (en fazla 4); **DPI değişince ekranda göster**, **Ne kadar kalsın?** (500–5000 ms) ve **Nerede görünsün?** (Alt orta, Üst orta, Orta).
- **Uygulama**: **Başlatma** kartında **Windows açılınca başlat** ve **Arka plan hizmeti** durumu (**Çalışıyor** / **Çalışmıyor**) ile **Başlat** düğmesi; **Yedek** kartında son yedek ve **Yedekten geri yükle…**; **Hakkında** kartında sürüm, **ApexPanel'i kaldır** satırı ve **Kaldır…** düğmesi bulunur.

## Açılışta başlatmayı kapatma

Ayar penceresinde **Uygulama** sayfasındaki **Windows açılınca başlat** anahtarını kapatın ya da tepsi menüsündeki **Windows açılışında başlat** seçeneğini kapatın.

## Bilmeniz gerekenler

- Orijinal Ajazz programı açıkken ApexPanel cihaza yazmaz.
- İlk yazmadan önce fare ayarlarının yedeği alınır.
- Stand ekranı görüntüsü cihazın flash'ına yazılır; geri okunamaz,
  yani cihazdan geri alınamaz.
