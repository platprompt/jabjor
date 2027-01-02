"""The recording panel, camera, devices and rescue. Uses the real microphone and camera for a few seconds;
their sound and picture are only measured, never shown, and are deleted at the end."""
import sys, tempfile, shutil
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
def ff(*a): return subprocess.run(["ffmpeg", "-v", "error", *map(str, a)], capture_output=True).stdout
def probe(f): return json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", str(f)], capture_output=True, text=True).stdout or "{}")
def cfg(p): return json.loads((p / "settings.json").read_text(encoding="utf-8"))
def rect(h): r = W.RECT(); u.GetWindowRect(h, C.byref(r)); return r.left, r.top, r.right, r.bottom
def started(p, wait=12):
    end = time.time() + wait; log = p / "log.txt"
    while time.time() < end:
        if log.exists() and "started" in log.read_text(encoding="utf-8"): return True
        time.sleep(0.02)
if u.FindWindowW("jabjor.Recorder", None): sys.exit("A recording is already running")
AREA = f"{AX + 200},{AY + 200},800,450"; out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
p = home(tempfile.mkdtemp(prefix="jab-panel-"), record_panel=True, record_countdown=0)
app = start("jabjor-recorder.exe", "--rect", AREA); h = find("jabjor.RecordPanel", 8); check("panel opens", h)
time.sleep(2.0)
if out: shot(h, out / "panel.png")
def tap(x, y): click(h, x, y); time.sleep(0.15)
tap(40, 75); tap(40, 195); cam = find("jabjor.Camera", 5); check("camera appears when switched on", cam)
time.sleep(3.0); r = rect(cam); check("inside the lower right of the area", AX + 600 < r[0] and r[2] <= AX + 1000 and r[3] <= AY + 650, r)
tap(470 - 22 - 20, 272); tap(300, 350); mouse_drag(h, (353, 96), (380, 96)); time.sleep(0.2)
if out: shot(h, out / "panel-on.png")
u.PostMessageW(h, 0x100, 0x0D, 0); check("recording starts with Enter", started(p) and gone("jabjor.RecordPanel", 2))
bar = find("jabjor.Recorder"); s = cfg(p)
check("choices are remembered", s["record_microphone"] and s["record_camera"] and s["record_fps"] == 60 and s["record_clicks"] and 105 < s["microphone_volume"] <= 200, {k: s[k] for k in ("record_fps", "microphone_volume", "record_clicks")})
t = time.time(); noted = False
while time.time() - t < 7.5 and not noted: noted = rect(bar)[3] - rect(bar)[1] > 60; time.sleep(0.05)
if out: shot(bar, out / "bar.png")

click(bar, 240, 24); time.sleep(1.5); click(bar, 332, 24); check("camera goes when switched off", gone("jabjor.Camera", 2)); time.sleep(1.5)
click(bar, 240, 24); time.sleep(1.0); post(bar, REC_STOP); code = app.wait(20)
v = pictures(p, "mp4"); check("one finished video and nothing left over", code == 0 and len(v) == 1 and v[0].name.startswith("jabjor_"), [x.name for x in v])
i = probe(v[0]); vs = next(s for s in i["streams"] if s["codec_type"] == "video"); dur = float(vs["duration"])
check("60 frames per second", abs(eval(vs["avg_frame_rate"]) - 60) < 1, vs["avg_frame_rate"])
x, y, cw, ch = r[0] - AX - 200, r[1] - AY - 200, r[2] - r[0], r[3] - r[1]
def patch(t): return ff("-ss", t, "-i", v[0], "-frames:v", 1, "-vf", f"crop={cw}:{ch}:{x}:{y},format=gray", "-f", "rawvideo", "-")
a, b = patch(0.3), patch(dur - 0.5); diff = sum(abs(m - n) for m, n in zip(a, b)) / max(len(a), 1)
check("the camera is in the video, then gone", diff > 4 and max(a) - min(a) > 40, f"difference {diff:.0f}")
raw = ff("-i", v[0], "-map", "0:a", "-ac", 1, "-ar", 8000, "-f", "s16le", "-"); import array
pcm = array.array("h", raw); loud = lambda a, b: (sum(k * k for k in pcm[int(a * 8000):int(b * 8000)]) / max(int((b - a) * 8000), 1)) ** 0.5
note = "a warning showed" if noted else "no warning"
print(f"loudness ({note}): microphone on {loud(0.3, 6):.1f}, off {loud(dur - 3.6, dur - 1.6):.1f}, on again {loud(dur - 0.7, dur - 0.1):.1f}")
head = open(v[0], "rb").read(64 << 10); check("ordinary MP4, not in pieces", b"moof" not in head and b"moov" in open(v[0], "rb").read())
shutil.rmtree(p, ignore_errors=True)

# Cut off in the middle: the process is ended without warning.
p = home(tempfile.mkdtemp(prefix="jab-cut-")); app = start("jabjor-recorder.exe", "--rect", AREA); check("second recording starts", started(p)); time.sleep(8); app.kill(); app.wait()
left = pictures(p, "mp4"); check("a working file is left", len(left) == 1 and left[0].name.startswith("rec-"), [(x.name, x.stat().st_size) for x in left])
n = subprocess.run([str(BIN / "jabjor-recorder.exe"), "--rescue"]).returncode; v = pictures(p, "mp4")
d = float(probe(v[0]).get("format", {}).get("duration", 0)) if v else 0
check("rescued", n == 1 and len(v) == 1 and v[0].name.startswith("jabjor_"), [x.name for x in v]); check("most of it is there", d > 4, f"{d:.1f} s of 8")
check("it plays to the end", v and not subprocess.run(["ffmpeg", "-v", "error", "-i", str(v[0]), "-f", "null", "-"], capture_output=True).stderr)

# Cancel leaves nothing behind.
(p / "settings.json").write_text(json.dumps({**cfg(p), "record_panel": True}), encoding="utf-8")
app = start("jabjor-recorder.exe", "--rect", AREA); h = find("jabjor.RecordPanel", 8); time.sleep(0.4); u.PostMessageW(h, 0x100, 0x1B, 0)
check("Esc cancels", app.wait(8) == 0 and len(pictures(p, "mp4")) == 1)
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
