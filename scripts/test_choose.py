"""The bar after an area is chosen: image, long page, video, a typed size, again or cancel, and changing the area first."""
import sys, tempfile, shutil
sys.stdout.reconfigure(encoding="utf-8")
from drive import *
from playwright.sync_api import sync_playwright
if u.FindWindowW("jabjor.Capture", None): sys.exit("jabjor is already running; close it first")
p = home(tempfile.mkdtemp(prefix="jab-choose-"), record_system_audio=False); app = start("jabjor.exe", "--background"); cap = find("jabjor.Capture"); time.sleep(0.5); ok = True
vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77); old = W.POINT(); u.GetCursorPos(C.byref(old))
u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = u.GetAncestor.restype = W.HWND; u.GetAncestor.argtypes = [W.HWND, W.UINT]; u.SetWindowPos.argtypes = [W.HWND, W.HWND] + [C.c_int] * 4 + [W.UINT]
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info, flush=True)
def at(x, y): return x + AX - vx, y + AY - vy
def drag(o, a, b): mouse_drag(o, at(*a), at(*b))
def choose(a=(300, 200), b=(900, 500)):
    post(cap, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.2); drag(o, a, b); time.sleep(0.25); return o
def buttons(y, x0=0, x1=1900):
    """The middle of each button of the bar, found on the screen in the row just inside their upper edge."""
    g = C.WinDLL("gdi32"); u.GetDC.restype = C.c_void_p; dc = C.c_void_p(u.GetDC(None)); row = [g.GetPixel(dc, x + AX, y + AY) == 0x2B2B2B for x in range(x0, x1)]; u.ReleaseDC(None, dc); v = []; n = 0
    while n < len(row):
        m = n
        while m < len(row) and row[m]: m += 1
        if m - n > 30: v.append(x0 + (n + m) // 2)
        n = m + 1
    return v
try:
    o = choose(); time.sleep(0.4); b = buttons(500 + 12 + 6 + 3, 250, 1000)
    check("the bar shows and nothing is captured yet", u.IsWindow(o) and len(b) == 5 and not pictures(p), b)
    if len(sys.argv) > 1:
        from PIL import ImageGrab; ImageGrab.grab((AX + 231, AY + 512, AX + 969, AY + 580), all_screens=True).save(pathlib.Path(sys.argv[1]) / "choose.png")
    y = 500 + 12 + 34; click(o, *at(b[0], y)); f = wait_new(p, 1); check("Image takes it", len(f) == 1 and size(f[0]) == (600, 300) and gone("jabjor.Overlay"), f and size(f[0]))
    o = choose(); drag(o, (900, 500), (1000, 560)); drag(o, (300, 350), (250, 350)); drag(o, (600, 380), (620, 400)); time.sleep(0.2); check("still asking after it was changed", u.IsWindow(o) and len(pictures(p)) == 1)
    post(o, 0x100, 0x0D); f = wait_new(p, 2); check("pulled at a corner and a side, then moved", len(f) == 2 and abs(size(f[1])[0] - 750) <= 1 and abs(size(f[1])[1] - 360) <= 1, f and size(f[-1]))
    o = choose(); drag(o, (800, 700), (1000, 800)); time.sleep(0.2); post(o, 0x100, 0x0D); f = wait_new(p, 3); check("dragging elsewhere chooses anew", len(f) == 3 and size(f[2]) == (200, 100), f and size(f[-1]))
    o = choose(); b = buttons(521, 250, 1000); click(o, *at(b[4], y)); check("Cancel closes it", gone("jabjor.Overlay", 2) and len(pictures(p)) == 3)
    # The size: a click in the first field, then keys as from the keyboard, also with another window in front.
    o = choose(); b = buttons(521, 250, 1000); click(o, *at((b[2] + b[3]) // 2 - 40, y)); time.sleep(0.15)
    for c in "640": key(ord(c))
    key(0x09)
    for c in "4001": key(ord(c))
    key(0x08); time.sleep(0.1)
    if len(sys.argv) > 1: ImageGrab.grab((AX + 231, AY + 512, AX + 969, AY + 580), all_screens=True).save(pathlib.Path(sys.argv[1]) / "size.png")
    key(0x0D); time.sleep(0.2); check("Enter ends the typing and takes nothing yet", u.IsWindow(o) and len(pictures(p)) == 3); key(0x0D); f = wait_new(p, 4); check("a typed size", len(f) == 4 and size(f[3]) == (640, 400), f and size(f[-1])); f and f[-1].unlink()
    o = choose(); b = buttons(521, 250, 1000); click(o, *at(b[3], y)); time.sleep(0.2); check("Choose again keeps the screen open", u.IsWindow(o) and not buttons(521, 250, 1000)); drag(o, (400, 300), (700, 450)); post(o, 0x100, 0x0D); f = wait_new(p, 4); check("and the next area counts", len(f) == 4 and size(f[3]) == (300, 150), f and size(f[-1])); f and f[-1].unlink()
    o = choose(); post(o, 0x100, 0x1B); check("so does Esc", gone("jabjor.Overlay", 2) and len(pictures(p)) == 3)
    o = choose(); b = buttons(521, 250, 1000); t = time.time(); click(o, *at(b[2], y)); r = find("jabjor.Recorder", 12); check("Video records it", r and gone("jabjor.Overlay"), f"{time.time() - t:.1f} s"); time.sleep(3)
    post(r, REC_STOP); gone("jabjor.Recorder", 15); v = wait_new(p, 1, "mp4", 8); d = v and subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0", str(v[0])], capture_output=True, text=True).stdout.strip(); check("the video has the size of the area", d == "600,300", d)
    with sync_playwright() as pw:
        br = pw.chromium.launch(headless=False, args=[f"--window-position={AX + 40},{AY + 40}", "--window-size=1000,820"]); pg = br.new_context(no_viewport=True).new_page()
        pg.set_content("<title>jabjor choose test</title><body style='margin:0'>" + "".join(f"<div style='height:100px;font:40px Arial;background:hsl({n * 47 % 360} 60% 75%)'>row {n}</div>" for n in range(40))); pg.wait_for_timeout(500)
        w = next(h for h in (u.FindWindowW("Chrome_WidgetWin_1", pg.title() + " - " + n) for n in ("Chromium", "Google Chrome for Testing")) if h); x, y2 = 560, 440; end = time.time() + 4
        while u.GetAncestor(u.WindowFromPoint(W.POINT(AX + x, AY + y2)), 2) != w:
            if time.time() > end: sys.exit("another window covers the page")
            awake(); u.SetWindowPos(w, -1, 0, 0, 0, 0, 0x53); time.sleep(0.05)
        u.SetCursorPos(AX + x, AY + y2); post(cap, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.25); click(o, *at(x, y2)); time.sleep(0.2); check("a click on the browser asks too", u.IsWindow(o) and len(pictures(p)) == 3)
        post(o, 0x100, ord("L")); f = wait_new(p, 4, wait=40); full = pg.evaluate("innerWidth"), 4000
        check("Long page takes the whole page, without the browser around it", len(f) == 4 and abs(size(f[3])[0] - full[0]) <= 16 and abs(size(f[3])[1] - full[1]) <= 2, (f and size(f[-1]), full)); br.close()
    post(cap, TRIGGER, 8); app.wait(5); home(p, capture_menu=False); app = start("jabjor.exe", "--background"); cap = find("jabjor.Capture"); time.sleep(0.5)
    choose(); f = wait_new(p, 5); check("with the menu turned off it is taken at once", len(f) == 5 and gone("jabjor.Overlay")); check("running", app.poll() is None)
finally:
    post(cap, TRIGGER, 8); time.sleep(0.5); u.SetCursorPos(old.x, old.y); check("quits cleanly", app.poll() == 0, app.poll())
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
