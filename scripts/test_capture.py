import sys, time, tempfile, subprocess
from drive import *
p = home(tempfile.mkdtemp(prefix="jab-cap-")); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
if u.FindWindowW("jabjor.Capture", None): sys.exit("jabjor is already running; close it first")
app = start("jabjor.exe", "--background"); h = find("jabjor.Capture"); time.sleep(0.6)
try:
    check("starts", h); idle = memory(app.pid)
    vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77)
    before = u.GetForegroundWindow()
    t = time.time(); key(0x2C); o = find("jabjor.Overlay", 3)
    check("PrintScreen opens the overlay", o, f"{(time.time()-t)*1000:.0f} ms")
    time.sleep(0.25)
    if len(sys.argv) > 1:
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "gdigrab", "-i", "desktop", "-frames:v", "1", sys.argv[1]])
    mouse_drag(o, (300 - vx, 200 - vy), (700 - vx, 450 - vy)); image(o); f = wait_new(p, 1)
    check("drag saves the region", len(f) == 1 and size(f[0]) == (400, 250), f and size(f[0]))
    check("overlay closes", gone("jabjor.Overlay"))
    time.sleep(0.2); key(0x2C); o = find("jabjor.Overlay", 3); time.sleep(0.1); post(o, 0x100, 0x1B)
    check("Esc cancels", gone("jabjor.Overlay") and len(pictures(p)) == 1)
    time.sleep(0.2); key(0x2C, (0x11,)); f = wait_new(p, 2)
    check("Ctrl+PrintScreen saves a whole monitor", len(f) == 2 and size(f[1]) in [(1920, 1080), (1080, 1920)], f and size(f[-1]))
    time.sleep(0.2); key(0x2C, (0x12,)); f = wait_new(p, 3)
    check("Alt+PrintScreen saves the active window", len(f) == 3, f and size(f[-1]))
    time.sleep(0.2); post(h, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.15); post(o, 0x100, 0x0D); f = wait_new(p, 4)
    check("Enter saves the monitor", len(f) == 4 and size(f[3]) in [(1920, 1080), (1080, 1920)])
    time.sleep(0.2); post(h, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.15); click(o, 900 - vx, 500 - vy); image(o); f = wait_new(p, 5)
    check("click saves the window under the mouse", len(f) == 5, f and size(f[-1]))
    with Clipboard() as clip:
        if clip.usable:
            time.sleep(0.2); post(h, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.2); post(o, 0x200, 0, xy(500 - vx, 400 - vy)); time.sleep(0.05); post(o, 0x100, ord("C")); time.sleep(0.3); got = clip.text()
            check("C copies the colour under the mouse", got and len(got) == 7 and got[0] == "#", got); check("and closes by itself", gone("jabjor.Overlay", 2) and len(pictures(p)) == 5)
        else: print("SKIP colour key: something other than text is on the clipboard")
    for n in range(12):
        post(h, TRIGGER, 1); o = find("jabjor.Overlay", 3); time.sleep(0.05); post(o, 0x100, 0x1B); gone("jabjor.Overlay")
    key(0x2C, (0x11,)); check("still works after 12 more rounds", len(wait_new(p, 6)) == 6)
    if u.FindWindowW("jabjor.Editor", None): print("SKIP opening it again: an editor is open")
    else:
        app2 = start("jabjor.exe", "--background"); check("a second start in the background does nothing", app2.wait(5) == 0 and not u.FindWindowW("jabjor.Overlay", None) and not u.FindWindowW("jabjor.Editor", None))
        t = time.time(); app2 = start("jabjor.exe"); e = find("jabjor.Editor", 8); check("opening it again shows the editor", app2.wait(5) == 0 and e and not u.FindWindowW("jabjor.Overlay", None), f"{(time.time()-t)*1000:.0f} ms"); time.sleep(0.5)
        u.ShowWindow(e, 6); time.sleep(0.4); start("jabjor.exe").wait(5); time.sleep(0.8); check("and brings back a minimised one", not u.IsIconic(e) and find("jabjor.Editor") == e); post(e, 0x10); check("which closes", gone("jabjor.Editor", 5))
        post(h, TRIGGER, 6); e = find("jabjor.Editor", 8); check("Open editor in the menu", e); time.sleep(0.5); post(e, 0x10); gone("jabjor.Editor", 5)
    time.sleep(1); print("memory idle", idle, "after use", memory(app.pid))
    check("running", app.poll() is None)
finally:
    post(h, TRIGGER, 8); time.sleep(0.5)
    check("quits cleanly", app.poll() == 0, app.poll())
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty")
sys.exit(not ok)
