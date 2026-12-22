"""Logo Featherdeck (karta z piórem). python generuj.py -> logo.svg, logo-small.svg, featherdeck.ico, preview.png (wymaga Chrome i Pillow)."""
import math, struct, io, subprocess, tempfile, pathlib
from PIL import Image
OUT = pathlib.Path(__file__).resolve().parent
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"

def path(cmds, ang, cx, cy, kx=1, ky=1):
    """Skaluje, obraca i przesuwa punkty; wynik w układzie 512x512, tylko M, L, C, Z."""
    r = math.radians(ang); c, s = math.cos(r), math.sin(r)
    return " ".join(k + " ".join(f"{cx+x*kx*c-y*ky*s:.1f},{cy+x*kx*s+y*ky*c:.1f}" for x, y in p) for k, *p in cmds) + " Z"
def card(ang, cx, cy, w, h, r=46):
    k = r*.55
    return path([("M", (-w+r, -h)), ("L", (w-r, -h)), ("C", (w-r+k, -h), (w, -h+r-k), (w, -h+r)), ("L", (w, h-r)), ("C", (w, h-r+k), (w-r+k, h), (w-r, h)),
                 ("L", (-w+r, h)), ("C", (-w+r-k, h), (-w, h-r+k), (-w, h-r)), ("L", (-w, -h+r)), ("C", (-w, -h+r-k), (-w+r-k, -h), (-w+r, -h))], ang, cx, cy)
def half(sx, g):
    return [("M", (sx*g, -172)), ("C", (sx*66, -122), (sx*96, -46), (sx*86, 26)), ("C", (sx*78, 84), (sx*48, 128), (sx*g, 142))]
def shapes(small):
    """cardB, cardA, featherA, featherB"""
    if small:
        f = lambda c: path(c, 26, 224, 266, .84, .8)
        return card(14, 326, 240, 122, 172, 50), card(-8, 212, 268, 134, 184, 50), f(half(-1, 14)), f(half(1, 14))
    f = lambda c: path(c, 26, 232, 258, .6, .68)
    quill = f([("M", (-10, 160)), ("L", (10, 160)), ("L", (10, 214)), ("L", (-10, 214))])
    right = f([("M", (10, -172)), ("C", (66, -122), (96, -46), (88, 14)), ("L", (10, 58))]) + " " + f([("M", (84, 44)), ("C", (74, 92), (46, 130), (10, 142)), ("L", (10, 88))])
    return card(14, 306, 246, 112, 158), card(-8, 218, 266, 112, 158), f(half(-1, 10)) + " " + quill, right

def rgb(h): return [int(h[i:i+2], 16) for i in (1, 3, 5)]
def mix(a, b, t): return "#" + "".join(f"{round(x+(y-x)*t):02X}" for x, y in zip(rgb(a), rgb(b)))
def lum(h):
    v = [c/255/12.92 if c/255 <= .04045 else ((c/255+.055)/1.055)**2.4 for c in rgb(h)]
    return .2126*v[0] + .7152*v[1] + .0722*v[2]
def contrast(a, b):
    a, b = sorted((lum(a), lum(b))); return (b+.05)/(a+.05)
def svg(theme, size=512):
    bg, fg = theme; small = size <= 24
    b, a, fa, fb = shapes(small)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 512 512"><rect id="bg" width="512" height="512" rx="124" fill="{bg}"/>'
            f'<path id="cardB" d="{b}" fill="{mix(fg, bg, .42)}"/><path id="cardA" d="{a}" fill="{fg}" stroke="{bg}" stroke-width="{26 if small else 16}"/>'
            f'<path id="featherA" d="{fa}" fill="{bg}"/><path id="featherB" d="{fb}" fill="{mix(bg, fg, .3)}"/></svg>')
def render(html, w, h):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        t = pathlib.Path(t); (t/"a.html").write_text("<meta charset=utf-8><style>*{box-sizing:border-box;margin:0}svg{display:block;flex:none}</style>"+html, encoding="utf-8")
        subprocess.run([CHROME, "--headless=new", "--disable-gpu", f"--user-data-dir={t/'c'}", "--default-background-color=00000000", f"--window-size={w},{h}", f"--screenshot={t/'a.png'}", (t/"a.html").as_uri()], check=True, capture_output=True)
        return Image.open(io.BytesIO((t/"a.png").read_bytes())).convert("RGBA")
# (card, onCard)
THEMES = {"Neutralny": ("#3E4249", "#F4F3F0"), "Exact": ("#00286D", "#F5F3F7"), "Pastel": ("#314578", "#EAEDFF"),
          "Mixed": ("#125225", "#BBFEC0"), "Gray": ("#474747", "#EEEEEE"), "Jasny (przykład)": ("#E4E2DD", "#2B2E33")}

if __name__ == "__main__":
    for n, (bg, fg) in THEMES.items():
        assert contrast(bg, fg) >= 4.5 and contrast(mix(fg, bg, .42), bg) >= 2, n
    N = THEMES["Neutralny"]
    (OUT/"logo.svg").write_text(svg(N), encoding="utf-8")
    (OUT/"logo-small.svg").write_text(svg(N, 24), encoding="utf-8")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    sheet = render("".join(f'<div style="position:absolute;left:0;top:{i*260}px">{svg(N, s)}</div>' for i, s in enumerate(sizes)), 600, 260*len(sizes))
    pngs = []
    for i, s in enumerate(sizes):
        b = io.BytesIO(); sheet.crop((0, i*260, s, i*260+s)).save(b, "PNG"); pngs.append(b.getvalue())
    head, off = struct.pack("<HHH", 0, 1, len(sizes)), 6+16*len(sizes)
    for s, p in zip(sizes, pngs):
        head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(p), off); off += len(p)
    (OUT/"featherdeck.ico").write_bytes(head+b"".join(pngs))
    assert Image.open(OUT/"featherdeck.ico").info["sizes"] == {(s, s) for s in sizes}
    bar = 'style="display:flex;align-items:center;gap:18px;padding:0 18px;height:66px;border-radius:12px;margin-top:10px;background:%s"'
    h = f'<div style="width:1700px;height:900px;padding:50px;background:#DCDFE3;color:#1A1C1F;font-family:Segoe UI;display:flex;gap:60px"><div>{svg(N, 520)}<div style="display:flex;gap:24px;align-items:end;margin-top:36px">{svg(N, 24).replace("width=\"24\" height=\"24\"", "width=\"200\" height=\"200\"", 1)}<p style="font-size:20px;width:280px">Wersja uproszczona, używana do 24 px</p></div></div><div style="flex:1;display:grid;grid-template-columns:repeat(3,1fr);gap:26px 32px;align-content:start">'
    for n, c in THEMES.items():
        row = "".join(svg(c, s) for s in (48, 32, 24, 20, 16))
        h += f'<div>{svg(c, 160)}<b style="display:block;font-size:20px;margin-top:10px">{n}</b><div {bar % "#1B1D21"}>{row}</div><div {bar % "#F7F8FA"}>{row}</div></div>'
    render(h+"</div></div>", 1700, 900).save(OUT/"preview.png")
