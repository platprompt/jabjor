"""Choosing shortcuts: click one, press the new key, and it works at once and after a restart."""
import tempfile, shutil
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
if u.FindWindowW("jabjor.Capture", None): sys.exit("jabjor is already running; close it first")
out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
p = home(tempfile.mkdtemp(prefix="jab-keys-")); CTRL, SHIFT, ALT, WIN, F9, F10, PRT, ESC, DEL = 0x11, 0x10, 0x12, 0x5B, 0x78, 0x79, 0x2C, 0x1B, 0x2E
def full(): return json.loads((p / "settings.json").read_text(encoding="utf-8"))
def cfg(): return full()["keys"]
def until(f, wait=8):
    """The answer as soon as it is right, so a busy PC only makes the test slower."""
    end = time.time() + wait
    while time.time() < end:
        try:
            if f(): return True
        except (KeyError, OSError, ValueError): pass
        time.sleep(0.03)
    return False
def saved(name, key): return until(lambda: cfg()[name] == key)
def run(): a = start("jabjor.exe", "--background"); w = find("jabjor.Capture"); time.sleep(0.6); return a, w
def opened(): o = find("jabjor.Overlay", 8); time.sleep(0.3); o and post(o, 0x100, ESC); gone("jabjor.Overlay"); time.sleep(0.2); return bool(o)
def nothing(): time.sleep(0.5); return not u.FindWindowW("jabjor.Overlay", None)
def tap(x, y): u.SendMessageW(win, 0x201, 1, xy(x, y)); time.sleep(0.1)
def choose(row, vk, *mods):
    tap(400, 84 + 54 * row + 23)
    # Keys must never land in another program's window.
    if not until(lambda: u.GetForegroundWindow() == win): raise SystemExit("the shortcut window lost the keyboard; stopped")
    key(vk, mods); time.sleep(0.25)
app, h = run()
try:
    r = W.RECT(); post(h, TRIGGER, 10); win = find("jabjor.Keys"); check("window opens", win)
    if not until(lambda: u.GetForegroundWindow() == win, 1.5):
        old = W.POINT(); u.GetCursorPos(C.byref(old)); u.GetWindowRect(win, C.byref(r)); u.SetCursorPos(r.left + 200, r.top + 432); u.mouse_event(2, 0, 0, 0, 0); u.mouse_event(4, 0, 0, 0, 0); until(lambda: u.GetForegroundWindow() == win); u.SetCursorPos(old.x, old.y)
    if out: shot(win, out / "keys.png")
    choose(0, F9, CTRL, SHIFT); check("new key is saved at once", saved("area", "Ctrl+Shift+F9"))
    if out: shot(win, out / "keys-saved.png")
    key(F9, (CTRL, SHIFT)); check("and works at once", opened())
    key(F9, (CTRL,)); check("only the exact combination", nothing())
    choose(0, PRT); check("PrintScreen can be chosen by pressing it", saved("area", "PrintScreen")); key(PRT); check("and it opens the capture", opened())
    choose(1, PRT); saved("area", ""); c = cfg(); check("a key moves, it is never used twice", (c["area"], c["screen"]) == ("", "PrintScreen"), c)
    if out: shot(win, out / "keys-moved.png")
    choose(0, ord("Q")); check("a typing key is refused", cfg()["area"] == ""); key(ord("C"), (CTRL,)); check("so is Ctrl+C", cfg()["area"] == "")
    if out: shot(win, out / "keys-refused.png")
    key(F10, (WIN, ALT)); check("still listening, takes Win and Alt too", saved("area", "Alt+Win+F10")); time.sleep(0.5); check("Start does not open", u.GetForegroundWindow() == win)
    key(F10, (WIN, ALT)); check("and it works", opened())
    choose(0, ESC); check("Esc keeps the old key", cfg()["area"] == "Alt+Win+F10" and u.IsWindow(win))
    choose(3, DEL); check("Delete removes a key", saved("long_page", ""))
    tap(400, 107)
    for _ in range(5): u.keybd_event(F9, 0, 0, 0); time.sleep(0.03)
    u.keybd_event(F9, 0, 2, 0); check("a key held down is learned once and starts nothing", saved("area", "F9") and nothing())
    tap(400, 107); u.PostMessageW(win, 0x6, 0, 0); time.sleep(0.2); key(F10, (CTRL, SHIFT)); time.sleep(0.2); check("stops listening when another window is used", cfg()["area"] == "F9")
    tap(40, 474); check("shortcuts can be turned off", until(lambda: not full()["own_print_screen"])); key(F9); check("then the key is free again", nothing())
    choose(0, F9, CTRL); check("choosing a key turns them on", until(lambda: full()["own_print_screen"]) and saved("area", "Ctrl+F9")); key(F9, (CTRL,)); check("and it works", opened())
    choose(0, ord("C"), CTRL, SHIFT); saved("area", "Ctrl+Shift+C")
    for m in (CTRL, SHIFT): u.keybd_event(m, 0, 0, 0)
    u.keybd_event(ord("C"), 0, 0, 0); o = find("jabjor.Overlay", 8); time.sleep(0.3)
    for _ in range(4): u.keybd_event(ord("C"), 0, 0, 0); time.sleep(0.03)
    for m in (ord("C"), SHIFT, CTRL): u.keybd_event(m, 0, 2, 0)
    time.sleep(1); check("a key the capture screen also uses can be held", o and u.IsWindow(o)); key(ESC); check("Esc from the keyboard cancels", gone("jabjor.Overlay"))
    choose(0, F9, CTRL); saved("area", "Ctrl+F9")
    u.PostMessageW(win, 0x100, ESC, 0); check("Esc closes the window", gone("jabjor.Keys", 2))
    post(h, TRIGGER, 8); app.wait(15); app, h = run(); key(F9, (CTRL,)); check("kept after a restart", opened())
    post(h, TRIGGER, 10); win = find("jabjor.Keys"); time.sleep(0.3); tap(400, 474); saved("area", "PrintScreen"); check("back to the first keys", cfg() == dict(area="PrintScreen", screen="Ctrl+PrintScreen", window="Alt+PrintScreen", long_page="Ctrl+Shift+PrintScreen", record="Shift+PrintScreen", delayed=""), cfg())
    key(PRT, (CTRL,)); f = wait_new(p, 1, wait=10); check("Ctrl+PrintScreen saves a picture by itself", len(f) == 1, f and size(f[0]))
finally:
    post(h, TRIGGER, 8); until(lambda: app.poll() is not None); check("quits cleanly", app.poll() == 0, app.poll())
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
