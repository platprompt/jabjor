"""Photograph the editor for a visual check. usage: look.py <picture.png> <output folder>"""
import sys, tempfile, shutil
from drive import *
src, out = sys.argv[1], pathlib.Path(sys.argv[2]); out.mkdir(exist_ok=True)
if u.FindWindowW("jabjor.Editor", None): sys.exit("The editor is already open; close it first")
p = home(tempfile.mkdtemp(prefix="jab-look-")); d = p / "pics" / "2026-12"; d.mkdir()
for n in ["20261226_094000_000", "20261226_091500_000", "20261225_180200_000", "20261225_164700_000"]: shutil.copy(src, d / f"jabjor_{n}.png")
(d / "jabjor_20261225_120000_000.mp4").write_bytes(b"x")
W0, H0 = size(src); f = W0 / 860
def item(id, kind, a, b, tip=(0, 0), color=0xE5383B, width=5, font=22, text=""):
    pt = lambda q: dict(x=q[0] * f, y=q[1] * f)
    return dict(id=id, kind=kind, a=pt(a), b=pt(b), tip=pt(tip), color=color, width=width * f, font=font * f, text=text)
doc = dict(items=[item(1, "Highlight", (570, 230), (816, 272), color=0xFFE94A), item(2, "Rect", (398, 146), (522, 194), width=4), item(3, "Step", (398, 146), (398, 146), font=18),
    item(4, "Blur", (92, 466), (240, 496), width=8), item(5, "Callout", (300, 440), (478, 486), (598, 412), text="เช็คยอดก่อนกด", font=20)], crop=None, scale=100)
(d / "jabjor_20261226_094000_000.json").write_text(json.dumps(doc), encoding="utf-8")
def run(theme, pic, steps, lang="en"):
    (p / "language").write_text(lang); (p / "theme").write_text(theme); app = start("jabjor-editor.exe", *([pic] if pic else [])); h = find("jabjor.Editor", 10); time.sleep(1.2)
    try: steps(h, theme)
    finally: post(h, 0x10); app.wait(5)
def main(h, t):
    shot(h, out / f"{t}.png")
    r = W.RECT(); u.GetClientRect(h, C.byref(r)); cx, cy = 56 + (r.right - 252) // 2, 52 + (r.bottom - 84) // 2
    if t == "dark":
        post(h, 0x100, ord("V")); click(h, cx - 40, cy + 200); time.sleep(0.3); shot(h, out / "dark-select.png")
        post(h, 0x100, ord("X")); time.sleep(0.2); mouse_drag(h, (cx - 300, cy - 200), (cx + 300, cy + 150)); time.sleep(0.2); shot(h, out / "dark-crop.png")
    else:
        old = W.POINT(); u.GetCursorPos(C.byref(old)); q = W.POINT(28, 230); u.ClientToScreen(h, C.byref(q)); u.SetCursorPos(q.x, q.y); time.sleep(0.4)
        shot(h, out / "light-tip.png"); u.SetCursorPos(old.x, old.y)
pic = d / "jabjor_20261226_094000_000.png"
run("dark", pic, main); run("light", pic, main)
if len(sys.argv) > 3:
    long = d / "jabjor_20261226_101500_000.png"; shutil.copy(sys.argv[3], long); run("dark", long, lambda h, t: shot(h, out / "dark-long.png"))
run("light", pic, lambda h, t: shot(h, out / "light-thai.png"), "th")
run("dark", None, lambda h, t: shot(h, out / "dark-empty.png"))
shutil.rmtree(p)
