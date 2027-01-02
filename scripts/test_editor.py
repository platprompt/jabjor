"""usage: test_editor.py <1280x720 test picture> <folder for screenshots>"""
import sys, tempfile, shutil
sys.stdout.reconfigure(encoding="utf-8")
from drive import *
src, out = sys.argv[1], pathlib.Path(sys.argv[2]); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
if u.FindWindowW("jabjor.Editor", None): sys.exit("The editor is already open; close it first")
p = home(tempfile.mkdtemp(prefix="jab-edit-")); d = p / "pics" / "2026-12"; d.mkdir()
for n in ["jabjor_20261225_210000_000", "jabjor_20261225_200000_000", "jabjor_20261224_090000_000"]: shutil.copy(src, d / (n + ".png"))
(d / "jabjor_20261223_100000_000.mp4").write_bytes(b"x")
pic = d / "jabjor_20261225_210000_000.png"; side = pic.with_suffix(".json"); original = pic.read_bytes()
t = time.time(); app = start("jabjor-editor.exe", pic); h = find("jabjor.Editor", 10)
while h and not u.IsWindowVisible(h): time.sleep(0.01)
check("editor opens", h, f"{(time.time()-t)*1000:.0f} ms"); time.sleep(0.6)
r = W.RECT(); u.GetClientRect(h, C.byref(r)); S = u.GetDpiForWindow(h) / 96
cx, cy, cw, ch = 56*S, 52*S, r.right - 252*S, r.bottom - 84*S
z = min((cw - 48*S) / 1280, (ch - 48*S) / 720, 1)
def at(x, y): return int(round(cx + cw/2 - 640*z) + x*z), int(round(cy + ch/2 - 360*z) + y*z)
def doc():
    time.sleep(0.7); return json.loads(side.read_text(encoding="utf-8")) if side.exists() else {"items": []}
def tool(c): post(h, 0x100, ord(c)); time.sleep(0.03)
def typed(s):
    end = time.time() + 3; e = None
    while not e and time.time() < end: e = u.FindWindowExW(h, None, "EDIT", None); time.sleep(0.02)
    for c in s: post(e, 0x102, ord(c))
    time.sleep(0.2); return e
u.FindWindowExW.restype = W.HWND; u.FindWindowExW.argtypes = [W.HWND, W.HWND, W.LPCWSTR, W.LPCWSTR]
try:
    for c, a, b in [("A", (150, 600), (420, 420)), ("R", (60, 60), (380, 220)), ("E", (440, 60), (640, 200)), ("L", (60, 660), (500, 660)), ("H", (700, 60), (1000, 120)), ("B", (700, 160), (1000, 300))]:
        tool(c); mouse_drag(h, at(*a), at(*b)); time.sleep(0.05)
    tool("N"); [click(h, *at(1080, 80 + 70*n)) for n in range(3)]
    items = doc()["items"]; check("shapes, highlight, blur and steps are saved on their own", len(items) == 9, len(items))
    want = [(420, 420), (380, 220), (640, 200), (500, 660), (1000, 120), (1000, 300)]
    off = max(abs(i["b"][k] - w[n]) for i, w in zip(items, want) for n, k in enumerate("xy"))
    off = max([off] + [max(abs(i["a"]["x"] - 1080), abs(i["a"]["y"] - 80 - 70*n)) for n, i in enumerate(items[6:])])
    check("each lands where the mouse was released", off < 2.5, f"largest miss {off:.1f} px")
    # The frame drawn first is long since let go; its own tool takes it again, by a corner, a side or the line.
    tool("R"); mouse_drag(h, at(380, 220), at(400, 250)); tool("R"); mouse_drag(h, at(60, 155), at(40, 155)); tool("R"); mouse_drag(h, at(120, 250), at(130, 260))
    items = doc()["items"]; f = items[1]; got = [f["a"]["x"], f["a"]["y"], f["b"]["x"], f["b"]["y"]]
    check("a frame drawn earlier is resized and moved", len(items) == 9 and max(abs(n - w) for n, w in zip(got, (50, 70, 410, 260))) < 4, (len(items), [round(n) for n in got]))
    shot(h, out / "editor-resize.png")
    tool("T"); click(h, *at(560, 380)); check("typing box appears", typed("ที่นี่ น้ำใจ ปู่ย่า"))
    shot(h, out / "editor-typing.png"); click(h, *at(1200, 690)); time.sleep(0.1)
    tool("C"); mouse_drag(h, at(700, 640), at(960, 520)); typed("กดปุ่มนี้เพื่อเริ่ม"); click(h, *at(1200, 690)); time.sleep(0.1)
    items = doc()["items"]; texts = [i["text"] for i in items if i["text"]]
    check("Thai text is kept exactly", texts == ["ที่นี่ น้ำใจ ปู่ย่า", "กดปุ่มนี้เพื่อเริ่ม"], texts)
    shot(h, out / "editor.png")
    # Every kind, each with its own tool after another one was in hand: pull a corner, see it grow, take it back.
    grew = []
    for c, kind in zip("ARELHBNTC", ("Arrow", "Rect", "Ellipse", "Line", "Highlight", "Blur", "Step", "Text", "Callout")):
        i = next(i for i in doc()["items"] if i["kind"] == kind); (ax, ay), (bx, by) = ((i[k]["x"], i[k]["y"]) for k in "ab"); tool(c)
        if kind == "Step": k = i["font"] * 0.85; click(h, *at(ax, ay)); bx, by = ax + k, ay + k
        if kind == "Ellipse": click(h, *at(ax, (ay + by) / 2))
        mouse_drag(h, at(bx, by), at(bx + 40, by + 24)); now = doc()["items"]; j = next(j for j in now if j["id"] == i["id"])
        if kind in ("Highlight", "Text", "Step"): shot(h, out / f"editor-resize-{kind}.png")
        if len(now) == len(items) and (j["font"] > i["font"] + 5 if kind in ("Step", "Text") else j["b"]["x"] > bx + 30): grew.append(kind)
        post(h, 0x100, 0x1B); time.sleep(0.02)
    check("every kind can be resized", len(grew) == 9, grew)
    # The pointer tells what a drag will do. This needs the real mouse, on this window.
    class CURSOR(C.Structure): _fields_ = [("cb", W.DWORD), ("flags", W.DWORD), ("h", C.c_void_p), ("at", W.POINT)]
    u.LoadCursorW.restype = C.c_void_p; u.LoadCursorW.argtypes = [C.c_void_p, C.c_void_p]; u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = W.HWND
    f = next(i for i in doc()["items"] if i["kind"] == "Rect"); (ax, ay), (bx, by) = ((f[k]["x"], f[k]["y"]) for k in "ab"); tool("R"); old = W.POINT(); u.GetCursorPos(C.byref(old)); wrong = []; seen = 0
    u.SetWindowPos(h, W.HWND(-1), 0, 0, 0, 0, 0x13)
    for name, place, want in (("corner", (bx, by), 32642), ("other corner", (bx, ay), 32643), ("side", (bx, (ay + by) / 2), 32644), ("top", ((ax + bx) / 2, ay), 32645), ("line", (ax + (bx - ax) / 4, ay), 32646), ("inside", (ax + 60, ay + 50), 32515)):
        q = W.POINT(*at(*place)); u.ClientToScreen(h, C.byref(q)); u.SetCursorPos(q.x + 3, q.y); u.SetCursorPos(q.x, q.y); time.sleep(0.15); now = W.POINT(); u.GetCursorPos(C.byref(now))
        if u.WindowFromPoint(q) != h or (now.x, now.y) != (q.x, q.y): continue
        i = CURSOR(cb=C.sizeof(CURSOR)); u.GetCursorInfo(C.byref(i)); seen += 1
        if i.h != u.LoadCursorW(None, want): wrong.append(name)
    u.SetWindowPos(h, W.HWND(-2), 0, 0, 0, 0, 0x13); u.SetCursorPos(old.x, old.y)
    if seen == 6: check("the pointer shows what a drag will do", not wrong, wrong)
    else: print("SKIP pointer: the mouse was in use, or this is not the screen in front")
    tool("X"); time.sleep(0.05); shot(h, out / "editor-crop.png")
    mouse_drag(h, at(30, 30), at(1180, 700)); post(h, 0x100, 0x0D)
    c = doc().get("crop"); check("crop applies", c and abs(c["w"] - 1150) < 4 and abs(c["h"] - 670) < 4, c)
    check("the original picture file is untouched", pic.read_bytes() == original)
    flat = out / "export.png"
    code = subprocess.run([str(BIN / "jabjor-editor.exe"), "--export", str(pic), str(flat)]).returncode
    check("export has the cropped size", code == 0 and size(flat) == (round(c["w"]), round(c["h"])), size(flat))
    with Clipboard() as clip:
        if clip.usable:
            tool("R"); q = at(40, 640); tool("I"); post(h, 0x200, 0, xy(*q)); time.sleep(0.1); shot(h, out / "editor-pick.png"); click(h, *q); time.sleep(0.15); got = clip.text()
            check("the dropper copies a colour of the picture", got and len(got) == 7 and got[0] == "#", got); shot(h, out / "editor-picked.png")
        else: print("SKIP dropper: something other than text is on the clipboard")
    second = start("jabjor-editor.exe", d / "jabjor_20261224_090000_000.png"); check("second launch reuses the window", second.wait(5) == 0 and app.poll() is None)
    time.sleep(0.5); b = C.create_unicode_buffer(200); u.GetWindowTextW(h, b, 200); check("and shows the new picture", "20261224" in b.value, b.value)
    def pull(v, side, dx, dy, look=None):
        """Drag an edge of the picture: side is where on it (0 to 1 across and down), v the part shown now."""
        z = min((cw - 48*S) / v[2], (ch - 48*S) / v[3], 1); a = [int(round(m + k*z*(f - 0.5) + (3 if f == 1 else -3 if f == 0 else 0))) for m, k, f in ((cx + cw/2, v[2], side[0]), (cy + ch/2, v[3], side[1]))]; b = [int(a[0] + dx*z), int(a[1] + dy*z)]
        post(h, 0x200, 0, xy(*a)); post(h, 0x201, 1, xy(*a))
        for n in range(1, 9): post(h, 0x200, 1, xy(*(a[i] + (b[i] - a[i]) * n // 8 for i in (0, 1)))); time.sleep(0.01)
        if look: time.sleep(0.1); shot(h, out / look)
        post(h, 0x202, 0, xy(*b)); side_file = d / "jabjor_20261224_090000_000.json"; time.sleep(0.9); c = json.loads(side_file.read_text(encoding="utf-8")).get("crop") if side_file.exists() else None
        return tuple(round(c[n]) for n in "xywh") if c else (0, 0, 1280, 720)
    close = lambda v, w: max(abs(m - n) for m, n in zip(v, w)) <= 4
    shot(h, out / "editor-edges.png"); tool("R"); v = pull((0, 0, 1280, 720), (1, 0.5), -300, 0, "edge-in.png"); check("the right edge cuts the picture", close(v, (0, 0, 980, 720)), v)
    v = pull(v, (0.5, 0), 0, 100); check("the upper edge too", close(v, (0, 100, 980, 620)), v); v = pull(v, (0, 0.5), 80, 0); v = pull(v, (0.5, 1), 0, -60); check("and the other two", close(v, (80, 100, 900, 560)), v)
    v = pull(v, (0, 0), -180, -200, "edge-out.png"); check("pulled out past the picture it gets room", close(v, (-100, -100, 1080, 760)), v); shot(h, out / "editor-room.png")
    code = subprocess.run([str(BIN / "jabjor-editor.exe"), "--export", str(d / "jabjor_20261224_090000_000.png"), str(flat)]).returncode; check("and is saved with it", code == 0 and size(flat) == v[2:], size(flat))
    v = pull(v, (0, 0), 101, 99); v = pull(v, (1, 1), 299, 61); check("back at its own edges it is the whole picture", v == (0, 0, 1280, 720), v)
    before = doc(); post(h, 0x100, ord("R")); time.sleep(0.05)
    for n in range(40): mouse_drag(h, at(100 + n*5, 100), at(300 + n*5, 300), 3)
    other = json.loads((time.sleep(1), (d / "jabjor_20261224_090000_000.json").read_text(encoding="utf-8"))[1])
    check("survives rapid drawing", len(other["items"]) >= 1 and app.poll() is None, len(other["items"]))
    print("memory", memory(app.pid))
finally:
    post(h, 0x10); t = time.time()
    while app.poll() is None and time.time() - t < 10: time.sleep(0.01)
    print(f"closed in {(time.time()-t)*1000:.0f} ms"); check("closing the window ends the process", app.poll() == 0 and time.time() - t < 1, app.poll())
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); sys.exit(not ok)
