"""DN Invoicing logo: an invoice sheet with a 'paid' tick on an emerald tile, plus the name.
Writes assets/brand/ and the app icon (crates/inv-app/assets/logo.png, logo.ico).
Run: python tools/logo/make_logo.py. Drawn 4x larger and scaled down for smooth edges."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

OUT = Path(__file__).resolve().parents[2] / "assets" / "brand"
S = 4  # supersampling
EMERALD = (16, 185, 129)
EMERALD_LIGHT = (52, 211, 153)
SLATE = (30, 41, 59)
FONTS = Path(r"C:\Windows\Fonts")


def mark(size):
    """The square mark, size x size pixels, transparent outside the tile."""
    n = size * S
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    # Tile with a soft top-to-bottom gradient
    grad = Image.new("RGBA", (n, n))
    gd = ImageDraw.Draw(grad)
    for y in range(n):
        t = y / (n - 1)
        c = tuple(round(EMERALD_LIGHT[i] * (1 - t) + EMERALD[i] * t) for i in range(3))
        gd.line([(0, y), (n, y)], fill=c + (255,))
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, n - 1, n - 1], radius=int(n * 0.22), fill=255)
    im.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(im)
    # Invoice sheet with a folded top-right corner
    l, t, r, b = n * 0.27, n * 0.18, n * 0.73, n * 0.82
    fold = n * 0.13
    d.polygon([(l, t), (r - fold, t), (r, t + fold), (r, b), (l, b)], fill=(255, 255, 255, 255))
    d.polygon([(r - fold, t), (r - fold, t + fold), (r, t + fold)], fill=(209, 250, 229, 255))
    # Text lines on the sheet
    lw = n * 0.035
    for i, w in enumerate([0.30, 0.22, 0.26]):
        y = t + n * (0.17 + i * 0.09)
        d.rounded_rectangle([l + n * 0.06, y, l + n * (0.06 + w), y + lw], radius=lw / 2, fill=(148, 163, 184, 255))
    # 'Paid' tick in a slate circle, overlapping the sheet's bottom-right
    cx, cy, cr = r - n * 0.02, b - n * 0.06, n * 0.15
    d.ellipse([cx - cr - n * 0.025, cy - cr - n * 0.025, cx + cr + n * 0.025, cy + cr + n * 0.025], fill=EMERALD + (255,))
    d.ellipse([cx - cr, cy - cr, cx + cr, cy + cr], fill=SLATE + (255,))
    d.line([(cx - cr * 0.45, cy + cr * 0.02), (cx - cr * 0.1, cy + cr * 0.38), (cx + cr * 0.5, cy - cr * 0.38)],
           fill=EMERALD_LIGHT + (255,), width=int(n * 0.045), joint="curve")
    return im.resize((size, size), Image.LANCZOS)


def full_logo(width, height, dn=None):
    """Mark on the left, 'DN Invoicing' on the right (for documents and the website)."""
    W, H = width * S, height * S
    im = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    m = mark(int(height * 0.8)).resize((int(H * 0.8), int(H * 0.8)), Image.LANCZOS)
    im.paste(m, (0, (H - m.height) // 2), m)
    d = ImageDraw.Draw(im)
    bold = ImageFont.truetype(str(FONTS / "segoeuib.ttf"), int(H * 0.42))
    semi = ImageFont.truetype(str(FONTS / "seguisb.ttf"), int(H * 0.42))
    x = m.width + int(H * 0.12)
    base = H // 2
    d.text((x, base), "DN", font=bold, fill=(dn or SLATE) + (255,), anchor="lm")
    x += d.textlength("DN ", font=bold)
    d.text((x, base), "Invoicing", font=semi, fill=EMERALD + (255,), anchor="lm")
    return im.resize((width, height), Image.LANCZOS)


mark(512).save(OUT / "dn-invoicing-mark-512.png")
mark(256).save(OUT / "dn-invoicing-mark-256.png")
full_logo(1200, 300).save(OUT / "dn-invoicing-logo-1200x300.png")
full_logo(1200, 300, (241, 245, 249)).save(OUT / "dn-invoicing-logo-dark-bg-1200x300.png")
# Preview on light and dark backgrounds
prev = Image.new("RGB", (1300, 820), (255, 255, 255))
prev.paste(Image.new("RGB", (1300, 410), (14, 16, 20)), (0, 410))
lg = full_logo(1000, 250)
prev.paste(lg, (150, 80), lg)
lgd = full_logo(1000, 250, (241, 245, 249))
prev.paste(lgd, (150, 490), lgd)
mk = mark(160)
prev.paste(mk, (1100, 120), mk)
prev.paste(mk, (1100, 530), mk)
# (preview.png: all versions on white and on dark, for checking by eye)
prev.save(OUT / "preview.png")

# The app's icon and sidebar logo
app_assets = Path(__file__).resolve().parents[2] / "crates" / "inv-app" / "assets"
mark(256).save(app_assets / "logo.png")
mark(256).save(app_assets / "logo.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
