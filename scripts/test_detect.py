"""Pointing at things: a browser, File Explorer and the bare screen, with the wheel for larger and smaller. Opens and closes windows of its own."""
import sys, tempfile, shutil
sys.stdout.reconfigure(encoding="utf-8")
from drive import *
from playwright.sync_api import sync_playwright
dwm = C.WinDLL("dwmapi"); u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = u.GetAncestor.restype = W.HWND; u.GetAncestor.argtypes = [W.HWND, W.UINT]
u.FindWindowExW.restype = W.HWND; u.FindWindowExW.argtypes = [W.HWND, W.HWND, W.LPCWSTR, W.LPCWSTR]; u.SetWindowPos.argtypes = [W.HWND, W.HWND] + [C.c_int] * 4 + [W.UINT]
if u.FindWindowW("jabjor.Capture", None): sys.exit("jabjor is already running; close it first")
p = home(tempfile.mkdtemp(prefix="jab-detect-")); app = start("jabjor.exe", "--background"); cap = find("jabjor.Capture"); time.sleep(0.5); ok = True; made = 0
vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77); old = W.POINT(); u.GetCursorPos(C.byref(old))
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info, flush=True)
def frame(h): r = W.RECT(); dwm.DwmGetWindowAttribute(W.HWND(h), 9, C.byref(r), 16); return r.right - r.left, r.bottom - r.top
def box(h): r = W.RECT(); u.GetWindowRect(W.HWND(h), C.byref(r)); return r.right - r.left, r.bottom - r.top
def near(a, b): return a and max(abs(a[n] - b[n]) for n in (0, 1)) <= 2
def show(h, x, y, wait=4):
    """In front at that point, or the test means nothing."""
    end = time.time() + wait
    while time.time() < end:
        awake(); u.SetWindowPos(h, -1, 0, 0, 0, 0, 0x53); time.sleep(0.05)
        if u.GetAncestor(u.WindowFromPoint(W.POINT(x, y)), 2) == h: return
    sys.exit("another window covers the one to point at")
def take(x, y, turns=0):
    """Capture mode, point, turn the wheel (down is smaller), click. The size of the picture."""
    global made
    u.SetCursorPos(x, y); post(cap, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.2); post(o, 0x200, 0, xy(x - vx, y - vy))
    for _ in range(abs(turns)): post(o, 0x20A, (0xFF88 if turns > 0 else 120) << 16, xy(x, y)); time.sleep(0.04)
    click(o, x - vx, y - vy); image(o); gone("jabjor.Overlay"); made += 1; f = wait_new(p, made); return size(f[-1]) if len(f) == made else None
class INFO(C.Structure): _fields_ = [("cb", W.DWORD), ("all", W.RECT), ("work", W.RECT), ("flags", W.DWORD)]
def monitor(x, y): u.MonitorFromPoint.restype = W.HANDLE; m = INFO(cb=C.sizeof(INFO)); u.GetMonitorInfoW(W.HANDLE(u.MonitorFromPoint(W.POINT(x, y), 2)), C.byref(m)); return m.all.right - m.all.left, m.all.bottom - m.all.top
folder = pathlib.Path(tempfile.mkdtemp(prefix="jab-files-")); [(folder / f"note {n}.txt").write_text("x") for n in range(5)]; ex = None
try:
    x, y = AX + 560, AY + 440; screen = monitor(x, y)
    with sync_playwright() as pw:
        br = pw.chromium.launch(headless=False, args=[f"--window-position={AX + 40},{AY + 40}", "--window-size=1000,820"]); pg = br.new_context(no_viewport=True).new_page()
        pg.set_content("<title>jabjor detect test</title><body style='background:#dfe8d8'><h1>Page"); pg.wait_for_timeout(500)
        b = next(h for h in (u.FindWindowW("Chrome_WidgetWin_1", pg.title() + " - " + n) for n in ("Chromium", "Google Chrome for Testing")) if h); show(b, x, y)
        got = take(x, y); check("a browser is outlined by itself", near(got, frame(b)), (got, frame(b)))
        page = tuple(pg.evaluate("[innerWidth, innerHeight]")); got = take(x, y, 1); check("one turn: only its page", near(got, page), (got, page))
        got = take(x, y, -1); check("one turn the other way: the screen", got == screen, (got, screen)); br.close()
    before = set(); P = C.WINFUNCTYPE(C.c_bool, W.HWND, W.LPARAM)
    def folders():
        v = []; h = None
        while h := u.FindWindowExW(None, h, "CabinetWClass", None): v.append(h)
        return set(v)
    before = folders(); subprocess.run(["explorer.exe", str(folder)]); end = time.time() + 12
    while not folders() - before and time.time() < end: time.sleep(0.1)
    new = folders() - before
    if len(new) != 1: print("SKIP File Explorer: it opened no window of its own")
    else:
        ex = new.pop(); time.sleep(1.5); u.ShowWindow(W.HWND(ex), 9); u.SetWindowPos(ex, -1, AX + 40, AY + 60, 1000, 760, 0x50); time.sleep(0.6); x, y = AX + 700, AY + 600; show(ex, x, y)
        got = take(x, y); check("File Explorer is outlined by itself", near(got, frame(ex)), (got, frame(ex)))
        sizes = [take(x, y, n) for n in (1, 2)]; check("turning: its lower part, then the files", all(sizes) and got[0] * got[1] > sizes[0][0] * sizes[0][1] > sizes[1][0] * sizes[1][1], sizes)
    check("running", app.poll() is None)
finally:
    if ex: post(ex, 0x10)
    post(cap, TRIGGER, 8); time.sleep(0.5); u.SetCursorPos(old.x, old.y); check("quits cleanly", app.poll() == 0, app.poll())
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); shutil.rmtree(folder, ignore_errors=True); sys.exit(not ok)
