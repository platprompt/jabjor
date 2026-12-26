"""The tray program saves what a crashed recorder left, both while it runs and at its next start."""
import sys, tempfile, shutil
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
for c in ("Capture", "Recorder"):
    if u.FindWindowW("jabjor." + c, None): sys.exit("jabjor is already running")
p = home(tempfile.mkdtemp(prefix="jab-resc-"), record_system_audio=False); vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77)
def clean(n, wait):
    e = time.time() + wait
    while time.time() < e:
        v = [f.name for f in pictures(p, "mp4")]
        if len(v) == n and all(f.startswith("jabjor_") for f in v): return v
        time.sleep(0.05)
    return False
app = start("jabjor.exe", "--background"); h = find("jabjor.Capture"); time.sleep(0.6); keep = None
try:
    post(h, TRIGGER, 5); o = find("jabjor.Overlay", 3); time.sleep(1.5); mouse_drag(o, (300 - vx, 200 - vy), (940 - vx, 560 - vy))
    r = find("jabjor.Recorder", 8); time.sleep(6); left = pictures(p, "mp4"); check("recording into a working file", len(left) == 1 and left[0].name.startswith("rec-"))
    pid = W.DWORD(); u.GetWindowThreadProcessId(r, C.byref(pid)); x = k.OpenProcess(1, False, pid.value); k.TerminateProcess(W.HANDLE(x), 1); k.CloseHandle(W.HANDLE(x)); time.sleep(0.05)
    keep = p / "keep.mp4"
    try: shutil.copy(left[0], keep)
    except OSError: keep = None
    v = clean(1, 10); check("saved by itself after the recorder died", v, v); check("the tray program is still there", app.poll() is None)
finally: post(h, TRIGGER, 8); time.sleep(0.6); check("quits", app.poll() == 0)
if not keep: keep = pictures(p, "mp4")[0]
shutil.copy(keep, left[0].with_name("rec-jabjor_20260101_000000_000.mp4"))
app = start("jabjor.exe", "--background"); h = find("jabjor.Capture")
try: v = clean(2, 10); check("saved at the next start", v, v)
finally: post(h, TRIGGER, 8); time.sleep(0.6); check("quits again", app.poll() == 0)
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
