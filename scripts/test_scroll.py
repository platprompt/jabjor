"""Capture a long page from a real browser and compare it with the browser's own full-page picture."""
import sys, tempfile, shutil
from drive import *
from playwright.sync_api import sync_playwright
from PIL import Image, ImageChops
u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = u.GetAncestor.restype = W.HWND; u.GetAncestor.argtypes = [W.HWND, W.UINT]
out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
W0, H0 = 1000, 820
words = "กาแฟ คั่วกลาง ดอยช้าง ส่งฟรี Roast fresh every week order before noon คำสั่งซื้อ ที่อยู่ จัดส่ง".split()
para = lambda n: " ".join(words[(n * 7 + k * (n % 5 + 1)) % len(words)] for k in range(30 + n % 23))
body = "".join(f"<h2>{n}. {words[n % len(words)]}</h2><p>{para(n)}</p>" + (f"<div class=b style='background:hsl({n*47%360} 60% 55%)'></div>" if n % 4 == 0 else "") + ("<div class=gap></div>" if n % 9 == 5 else "") for n in range(1, 41))
html = """<meta charset=utf-8><title>jabjor scroll test</title><style>*{box-sizing:border-box}body{margin:0;font:17px/1.6 'Leelawadee UI';color:#222}
header{position:sticky;top:0;height:58px;background:#3b2418;color:#fff;padding:14px 24px;font-weight:700;z-index:2}
main{padding:10px 0 40px 40px;width:850px}.b{height:150px;border-radius:12px;margin:12px 0}.gap{height:340px}
#chat{position:fixed;right:24px;bottom:24px;width:64px;height:64px;border-radius:50%;background:#16a34a;color:#fff;text-align:center;line-height:64px;font-weight:700}
aside{position:fixed;right:40px;top:120px;width:140px;font-size:14px}</style><header>ร้านกาแฟดอยเช้า</header>""" 
end = "<footer style='background:#222;color:#fff;padding:40px'>จบหน้า</footer>"
pages = {
    "plain": html + f"<main>{body}</main>" + end,
    "chat": html + f"<main>{body}</main>" + end + "<div id=chat>Chat</div>",
    "moving": html + "<main><div id=m style='height:120px;background:#e11'></div>" + body + "</main>" + end + "<script>let n=0;setInterval(()=>m.style.background=`hsl(${n+=13} 80% 50%)`,40)</script>",
    "lazy": html + "<main id=x></main><script>let n=0;const rows=" + json.dumps([f"<h2>{n}. {words[n % len(words)]}</h2><p>{para(n)}</p>" for n in range(1, 61)]) + ";const add=()=>{for(let k=0;k<12&&n<rows.length;k++)x.insertAdjacentHTML('beforeend',rows[n++])};add();onscroll=()=>{if(innerHeight+scrollY>document.body.scrollHeight-60&&n<rows.length)setTimeout(add,250)}</script>",
}
ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info, flush=True)
if u.FindWindowW("jabjor.Capture", None): sys.exit("jabjor is already running; close it first")
p = home(tempfile.mkdtemp(prefix="jab-scroll-")); app = start("jabjor.exe", "--background"); cap = find("jabjor.Capture"); time.sleep(0.5)
vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77)
old = W.POINT(); u.GetCursorPos(C.byref(old))
def begin(b, long=True):
    r = W.RECT(); u.GetWindowRect(b, C.byref(r)); x, y = r.left + 500, r.top + 400
    u.SetCursorPos(x, y); time.sleep(0.1); post(cap, TRIGGER, 9); o = find("jabjor.Overlay"); time.sleep(0.25)
    click(o, x - vx, y - vy); gone("jabjor.Overlay")
def watch():
    """Look at the Enter keycap on screen again and again while the page scrolls."""
    g = C.WinDLL("gdi32"); u.GetDC.restype = C.c_void_p; g.GetPixel.argtypes = [C.c_void_p, C.c_int, C.c_int]; g.GetPixel.restype = W.DWORD
    s = find("jabjor.Scroll"); time.sleep(0.3); r = W.RECT(); looks = blinks = 0; dc = C.c_void_p(u.GetDC(None)); first = None
    for f in (g.CreateCompatibleDC, g.CreateCompatibleBitmap, g.SelectObject): f.restype = C.c_void_p
    mem = C.c_void_p(g.CreateCompatibleDC(dc)); bmp = C.c_void_p(g.CreateCompatibleBitmap(dc, 230, 1)); g.SelectObject(mem, bmp)
    while u.IsWindow(s) and u.GetWindowRect(s, C.byref(r)):
        g.BitBlt(mem, 0, 0, 230, 1, dc, r.left + 165, r.top + 14, 0xCC0020); row = [g.GetPixel(mem, x, 0) for x in range(0, 230, 6)]
        if not u.IsWindow(s): break
        first = first or row; looks += 1; blinks += row != first
    g.DeleteDC(mem); g.DeleteObject(bmp); u.ReleaseDC(None, dc); return looks, blinks
try:
    with sync_playwright() as pw:
        br = pw.chromium.launch(headless=False, args=[f"--window-position={AX + 40},{AY + 40}", f"--window-size={W0},{H0}"])
        pg = br.new_context(no_viewport=True).new_page(); n = 0
        def show(name):
            pg.goto("about:blank"); pg.set_content(pages[name]); pg.wait_for_timeout(400)
            b = u.FindWindowW("Chrome_WidgetWin_1", pg.title() + " - Chromium") or u.FindWindowW("Chrome_WidgetWin_1", pg.title() + " - Google Chrome for Testing")
            assert b, "test browser window not found"
            for k in range(40):
                awake(); u.SetWindowPos(b, W.HWND(-1), 0, 0, 0, 0, 0x43); time.sleep(0.05)
                if u.GetAncestor(u.WindowFromPoint(W.POINT(AX + 560, AY + 440)), 2) == b: return b
            q = u.WindowFromPoint(W.POINT(AX + 560, AY + 440)); c = C.create_unicode_buffer(80); u.GetClassNameW(u.GetAncestor(q, 2), c, 80); r = W.RECT(); u.GetWindowRect(b, C.byref(r))
            sys.exit(f"the test browser window at {r.left, r.top, r.right, r.bottom} is covered by another window: {c.value}")
        for name in [x for x in pages if len(sys.argv) < 3 or x in sys.argv[2]]:
            b = show(name); n += 1; t = time.time(); begin(b); seen = watch(); f = wait_new(p, n, wait=30); took = time.time() - t
            if len(f) < n: check(name, False, "no picture"); n = len(f); continue
            got = Image.open(f[-1]).convert("RGB"); dims = pg.evaluate("[document.documentElement.scrollHeight, document.documentElement.clientWidth]")
            pg.evaluate("scrollTo(0,0)"); pg.wait_for_timeout(200)
            want = pg.screenshot(full_page=True, path=p / "want.png") and Image.open(p / "want.png").convert("RGB")
            w = min(got.width, want.width); same = got.height == want.height; bad = -1
            if same:
                top = 260 if name == "moving" else 0
                diff = ImageChops.difference(got.crop((0, top, w, got.height)), want.crop((0, top, w, got.height))).convert("L").point(lambda v: 255 if v > 24 else 0)
                rows = diff.resize((1, diff.height), Image.BOX).tobytes(); bad = sum(v > 0 for v in rows)
            if name == "chat":  # the browser draws the button by the first screen, we draw it by the last
                green = [y for y in range(got.height) if got.getpixel((w - 56, y)) == (22, 163, 74)]
                check("chat: the button appears once, at the end", 0 < len(green) <= 64 and green[0] > got.height - 100, len(green)); bad -= 128
            check(f"{name}: same as the browser's own picture", same and bad <= got.height * 0.01, f"{got.size} want {want.size} page {dims}, {bad} rows differ, {took:.1f} s")
            check(f"{name}: the bar does not blink", seen[0] > 40 and seen[1] == 0, f"{seen[1]} of {seen[0]} looks")
            if same and bad: print("   rows", [y for y, v in enumerate(rows) if v][:3], [y for y, v in enumerate(rows) if v][-3:])
            if out: shutil.copy(f[-1], out / f"scroll-{name}.png"); want.save(out / f"scroll-{name}-want.png")
        b = show("plain"); begin(b); s = find("jabjor.Scroll"); time.sleep(1.2)
        if out: shot(s, out / "scroll-hint.png")
        key(0x1B); check("Esc cancels", gone("jabjor.Scroll") and (time.sleep(0.6) or len(pictures(p)) == n))
        b = show("plain"); begin(b); find("jabjor.Scroll"); time.sleep(2); key(0x0D); f = wait_new(p, n + 1); n += 1
        check("Enter keeps what it has", len(f) == n and 900 < size(f[-1])[1] < 8000, f and size(f[-1]))
        pg.set_content("<title>jabjor scroll test</title><h1>Short page</h1>"); pg.wait_for_timeout(300); begin(b); f = wait_new(p, n + 1, wait=10)
        check("a page that does not scroll gives what is on screen", len(f) == n + 1 and size(f[-1])[1] < 900, f and size(f[-1]))
        br.close()
    print("memory", memory(app.pid)); check("running", app.poll() is None)
finally:
    u.SetCursorPos(old.x, old.y); post(cap, TRIGGER, 8); time.sleep(0.5)
    if app.poll() is None: app.kill()
    log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p)
sys.exit(not ok)
