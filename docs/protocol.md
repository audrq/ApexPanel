# AJ159 APEX protokol notları

Etiketler: **Doğrulandı (2026-12-13)** = gerçek cihazda ya da orijinal programın kaydedilmiş trafiğinde görüldü; **JS'ten, doğrulanmadı** = orijinal sürücünün (2.1.94) `main_ace02afb.js` dosyasından çıkarıldı; **Doğrulanmadı** = neden yanında yazılı.
Kayıtlar (`docs/captures/`): [frida-iot-feature.txt](captures/frida-iot-feature.txt) (orijinal programın trafiği), [mouse-relay.txt](captures/mouse-relay.txt), [listen-dpi.txt](captures/listen-dpi.txt), [scan-dongle-bit7-inv.txt](captures/scan-dongle-bit7-inv.txt), [frida-hook.js](captures/frida-hook.js) (kayıt betiği).

## Aygıtlar ve arayüzler
| Madde | Durum |
|---|---|
| Stand/2.4G alıcı: VID 0x3151, PID 0x5007 | Doğrulandı (2026-12-13) |
| Komut arayüzü MI_02: usage_page **0xFFFF** (JS'teki 0xFF00 yanlış), usage 2, feature report 65 bayt (report id 0 + 64), giriş/çıkış raporu yok | Doğrulandı (2026-12-13) |
| MI_01 COL04: usage_page 0xFFFF, usage 1, 4 baytlık giriş raporu (bildirimler) | Doğrulandı (2026-12-13) |
| Fare, kablolu: VID 0x3151, PID 0x4026, aynı arayüz düzeni varsayımı | Doğrulanmadı: kablolu fare Faz 1'de denenmedi |
| Orijinal sürücü süreci `iot_driver_v193.exe` (sonek sürüme göre değişir); koruma `iot_driver` ile başlayan `.exe` adlarını yakalıyor | Doğrulandı (2026-12-13) |

## Paket ve sağlama
| Madde | Durum |
|---|---|
| 64 bayt yük, bayt 0 komut; akış `SetFeature` sonra `GetFeature`; GET = SET \| 0x80 | Doğrulandı (2026-12-13) |
| BIT7: `p[7] = 0xFF - (p[0..7] toplamı & 0xFF)`; yanlış sağlamalı pakete alıcı cevap vermez | Doğrulandı (2026-12-13) |
| Röle komutları F7 ve FC sağlamasız (NONE); ötekilerin hepsi BIT7 | Doğrulandı (2026-12-13) |
| BIT8 (`buf[8]`) sağlama türü | JS'ten, doğrulanmadı |

## Geçerlilik kuralı (bayat tampon)
Alıcı cevap vermediği komutta `GetFeature` bir önceki cevabı döndürür. Cevap yalnızca `cevap[0] == gönderilen komut` ise geçerlidir. Doğrulandı (2026-12-13).

## Alıcı komutları
| Komut | Cevap / anlam | Durum |
|---|---|---|
| 165 GETTFTLCDDATA | `A5 01 00…`; görüntü verisi yok | Doğrulandı (2026-12-13) |
| 173 GETOLED_VERSION | `AD 04 01` = oledVersion 0x0104, flash 0 | Doğrulandı (2026-12-13) |
| 241 (0xF1, BIT7) | `F1 DF 06 00…`; orijinal ~8 sn'de bir soruyor | Doğrulandı (2026-12-13); anlamı bilinmiyor |
| 247 (0xF7, NONE) röle durumu | `[0]` 1 = fare cevabı hazır; `[2]` pil %; `[5]` işlenirken 0, boştayken 1; `[3]`=01, `[6]`=02 anlamsız | Doğrulandı (2026-12-13); `[3]`, `[6]` bilinmiyor |
| 252 (0xFC, NONE) röle oku | Fareden gelen 64 baytlık cevap | Doğrulandı (2026-12-13) |
| 253 (0xFD) durum | `AA 55 01 00…` | Doğrulandı (2026-12-13); `[2]` anlamı doğrulanmadı |
| `FE 40` (sonraki paket uzunluğu 64) ve `F6 05` | Orijinal açılışta gönderiyor; röle bunlar olmadan da çalıştı | Doğrulandı (2026-12-13); F6 anlamı bilinmiyor |

0xFE yasak listede kalır, F6 gönderilmez.

## Fareye röle akışı
Ek bayt ya da sarma yok. Doğrulandı (2026-12-13), orijinal programın trafiğiyle ve apexprobe ile.
1. Fare komutunu BIT7 ile `SetFeature` ile gönder; cevabını okuma.
2. `F7` (NONE) + `GetFeature`; `cevap[0] == 1` olana kadar ~60 ms arayla tekrarla (gözlenen bekleme 0,1-0,4 sn).
3. `FC` (NONE) + `GetFeature` = fare cevabı; geçerlilik `cevap[0] == fare komutu`.

## Fare cevapları
Yankılı cevaplarda `[0..8]` isteğin başlığının yankısıdır: `[7]` isteğin BIT7 sağlamasıdır (212 için `2B`, 211 için `2C`); cevap verisi için ayrı bir sağlama görülmedi. Doğrulandı (2026-12-13), `mouse-relay.txt`.

| Komut | Düzen | Durum |
|---|---|---|
| 128 GET_REV | `80 00 03 00…` | Doğrulandı (2026-12-13) |
| 143 GET_INFOR | `8F DB 06 00 00 05 00 70` | Doğrulandı (2026-12-13) |
| 212 OPTIONPARAM1 (istekte `[1]` = profil) | `[1]` profil, `[2]` etkin DPI kademesi (0 tabanlı), `[3]` kademe üst sınırı (8), `[8..24]` 8 DPI u16 LE (400, 800, 1200, 1600, 2400, 3200, 0, 0), `[24..40]` ikinci 8'li (büyük olasılıkla Y), `[40..64]` kademe renkleri (RGB). Profil 1 de cevap verdi (dahili yuva) | Doğrulandı (2026-12-13); ikinci 8'linin Y olması doğrulanmadı |
| 211 OPTIONPARAM0 | `[8]` profil, `[9]` tarama hızı (0x82 = 4000 Hz; 1=1000, 2=500, 4=250, 8=125, 0x81=8000, 0x84=2000), `[10]` debounce 4 ms, `[12..14]` bayraklar (0x0004 smooth), `[50]`/`[51]` x/y hassasiyet 0x64, `[52]` kaldırma 0, `[53]` açı yakalama 1 | Doğrulandı (2026-12-13); ışık `[24..32]` ve uyku `[40..48]` alt alanları çözülmedi |

İkinci kayıtta orijinal program 211 ve 212 isteklerini bizimkiyle bayt bayt aynı gönderdi (`D3 …2C`, `D4 00 …2B`) ve aynı cevapları aldı; röle akışı ve bu iki çözücü orijinalle doğrulandı (2026-12-13).
| 208 KEYMATRIX | Komut yankısı YOK: veri bayt 0'dan başlar; 4 baytlık girişler (`01 00 F0 00`, `01 00 F1 00`, …). Geçerlilik yankıyla denetlenemez | Doğrulandı (2026-12-13) |
| 209 FNMATRIX | Yankısız; cevap `FF FF …` (Fn katmanı boş görünüyor) | Doğrulandı (2026-12-13) |
| 130, 131 | Tamamı sıfır (pil için fareye sorulmaz) | Doğrulandı (2026-12-13) |
| 133, 145, 146 | Yalnızca komut yankısı + sağlama; bu farede veri yok | Doğrulandı (2026-12-13) |

Fare komut tablosu (orijinalde `MOUSE_SET_OPTIONPARAM0` içeren tek sınıf), JS'ten, doğrulanmadı (yalnızca yukarıda geçenler doğrulandı):
SET_REV=0, GET_REV=128, SET_WIRELESS_SYNC=1, SET_RESERT=2, SET/GET_REPORT=4/132, SET/GET_PROFILE=5/133,
SET/GET_KBOPTION=6/134, SET/GET_KEYMATRIX=9/137, SET/GET_KEYENABLE=10/138, SET/GET_MACRO=11/139,
GET_INFOR=143, SET/GET_FN=16/144, SET/GET_DEBOUNCE=17/145, SET/GET_SLEEPTIME=18/146,
SET_USERGIFSTART=24, SET_USERGIF=25, SET/GET_OLEDOPTION=34/162, SETTFTLCDDATA=37, GETTFTLCDDATA=165,
SET_OLEDCLOCK=40, SET/GET_SCREEN_24BITDATA=41/169, SET/GET_OLEDEFFECT=43/171,
SET/GET_FLASHCHIPERASSE=44/172, GETOLED_VERSION=173, SET/GET_OLED_BOOT=48/176, SET/GET_OLED_BOOTSTART=49/177,
MOUSE_SET/GET_KEYMATRIX=80/208, MOUSE_SET/GET_FNMATRIX=81/209, MOUSE_SET/GET_USERPIC=82/210,
MOUSE_SET/GET_OPTIONPARAM0=83/211, MOUSE_SET/GET_OPTIONPARAM1=84/212, SET_DOWNCOUNT=85,
SET/GET_CONTROLRECOIL=96/224, BIGCMDDELAY=500 ms. Başka ailelerde: SETTFTFLASHDATA=50, GETTFTFLASHDATA=178.

## Pil
Pil yüzdesi alıcının F7 cevabında `[2]` baytında (gözlenen 0x57-0x5B = 87-91, yavaşça değişiyor); orijinal program pili bu yolla okuyor. Kullanıcı teyidi (2026-12-13, ikinci kayıt): orijinal program pili yüzde değil çubuk olarak gösteriyor; kullanıcı ~%75–90 okudu, aynı anda F7[2] = 0x56 = 86 → tutarlı. Fare kapalıyken davranışı doğrulanmadı (Faz 2). Durum (şarj/dolu) baytı bilinmiyor.
JS'teki GET_BATTERY (130/131; `[1]` yüzde, `[2]` durum, `[3]` batteryLp) bu farede kullanılmıyor (fare boş cevap veriyor); JS'ten, doğrulanmadı.

## DPI bildirimi
MI_01 COL04 giriş raporu: `05 0C <kademe> 00` (kademe 0 tabanlı), ardından `05 0F 01 00` ve `05 0F 00 00`. Doğrulandı (2026-12-13), `listen-dpi.txt`.

## Saat
`SET_OLEDCLOCK` (40, BIT7), orijinalin trafiğinden: `28 00 00 00 00 00 00 D7 07 EA 0C 0D 11 38 17`. `[7]` sağlama, `[8..9]` yıl büyük-endian (0x07EA = 2026), `[10]` ay, `[11]` gün, `[12]` saat, `[13]` dakika, `[14]` saniye. Doğrulandı (2026-12-13, kayıttan); cihaza yazma denenmedi (Faz 4).

## Stand ekranı
128x128, 16 bit renk (büyük olasılıkla RGB565). `SETTFTLCDDATA` (37) başlığı: `[0]` komut, `[1]` geçerli kare, `[2]` kare sayısı, `[3]` kare gecikmesi; paket başına 56 bayt görüntü; yuvalar `layer 1-5`. JS'ten, doğrulanmadı (yazma gerektirir, Faz 4).

## Tasarımdaki 5 bilinmeyenin durumu
| # | Bilinmeyen | Durum |
|---|---|---|
| 1 | Bayt düzeni ve sağlama | Çözüldü: BIT7 ve röle akışı |
| 2 | SETTFTLCDDATA ile SETTFTFLASHDATA farkı | Açık: yazma gerektirir, Faz 4 |
| 3 | DPI bildirimi | Var: COL04, `05 0C` |
| 4 | Dahili profil yuvası | Okuma tarafı var (OPTIONPARAM1 profil 1 cevap verdi); yuva değiştirme yazma gerektirir, Faz 2 |
| 5 | Ekran içeriği geri okunabilir mi | Büyük olasılıkla hayır (165 yalnızca `A5 01` döndürüyor); kesin sonuç Faz 4 |

## Yasak komutlar (asla gönderilmez)
0 SET_REV, 1 SET_WIRELESS_SYNC, 2 SET_RESERT, 44/172 FLASHCHIPERASSE, 48/176 OLED_BOOT, 49/177 OLED_BOOTSTART,
başka ailelerden 64, 65, 67, 68, 127, 192, 193, 195, 196. Ek olarak 0xFE (uzunluk bildirimi) ve F6 gönderilmez.
Alıcının kendi komut alanı (0xF0-0xFF) GET = SET | 0x80 kuralına uymaz (`FE 40`, `F6 05` ayar komutları). Güvenlik süzgeci bu aralıkta yalnızca F1, F7, FC, FD'ye izin verir; aralıktaki öteki her değer yasaktır (`safety::DONGLE_RANGE_ALLOWED`).

## Kaynaklar
- Orijinal sürücü 2.1.94: `%LOCALAPPDATA%\Programs\AJAZZ Driver（R）\resources\app\dist\static\js\main_ace02afb.js`
- Faz 1 planı: [docs/superpowers/plans/2026-12-13-faz1-protokol-ve-cekirdek.md](superpowers/plans/2026-12-13-faz1-protokol-ve-cekirdek.md)
- Kayıtlar: `docs/captures/` (üstteki bağlantılar)
