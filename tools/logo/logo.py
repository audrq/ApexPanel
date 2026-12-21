# ApexPanel logosunu (A harfi ve küçük ekran) vektör koordinatlardan .ico olarak üretir.
# Koordinatlar seçilen 1024 px taslaktan; 146..878 karosu tuvalin tamamına yayılır.
import pathlib
from PIL import Image, ImageDraw

KARO, VURGU = (25, 25, 30, 255), (160, 236, 28, 255)
A = [(260, 747), (512, 276), (763, 747), (668, 747), (512, 453), (355, 747)]
EKRAN = (461, 615, 563, 717)
KOK = pathlib.Path(__file__).resolve().parents[2]

def ciz(boyut):
    k = 8  # aşırı örnekleme ile kenar yumuşatma
    s = boyut * k
    olcek = s / 732
    n = lambda x, y: ((x - 146) * olcek, (y - 146) * olcek)
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, s - 1, s - 1), radius=110 * olcek, fill=KARO)
    d.polygon([n(*p) for p in A], fill=VURGU)
    d.rectangle((*n(EKRAN[0], EKRAN[1]), *n(EKRAN[2], EKRAN[3])), fill=VURGU)
    return img.resize((boyut, boyut), Image.LANCZOS)

boyutlar = [16, 20, 24, 32, 40, 48, 64, 256]
resimler = [ciz(b) for b in boyutlar]
hedef = KOK / "crates" / "apexpanel" / "assets" / "apexpanel.ico"
resimler[-1].save(hedef, format="ICO", sizes=[(b, b) for b in boyutlar], append_images=resimler[:-1])
print(hedef, hedef.stat().st_size, "bayt")

png_hedef = KOK / "crates" / "apexpanel" / "assets" / "logo-128.png"
ciz(128).save(png_hedef, format="PNG")
print(png_hedef, png_hedef.stat().st_size, "bayt")
