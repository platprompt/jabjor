import sys, tempfile, re
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
def probe(f): return json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-count_frames", "-of", "json", f], capture_output=True, text=True).stdout)
if u.FindWindowW("jabjor.Recorder", None): sys.exit("A recording is already running")
p = home(tempfile.mkdtemp(prefix="jab-rec-"), record_microphone="--mic" in sys.argv, record_clicks=True)
here = pathlib.Path(__file__).parent
scene = subprocess.Popen([sys.executable, str(here / "scene.py"), "6500", "18000"]); time.sleep(1.2)
app = start("jabjor-recorder.exe", "--rect", "200,200,640,360"); bar = find("jabjor.Recorder", 8); check("recorder starts", bar); log = p / "log.txt"; t = time.time()
while time.time() - t < 12 and not (log.exists() and "started" in log.read_text(encoding="utf-8")): time.sleep(0.01)
t1 = time.time(); time.sleep(3)
was = W.POINT(); u.GetCursorPos(C.byref(was)); u.SetCursorPos(420, 420); time.sleep(0.05); clicked = time.time() - t1; u.mouse_event(2, 0, 0, 0, 0); u.mouse_event(4, 0, 0, 0, 0); time.sleep(0.6); u.SetCursorPos(was.x, was.y)
time.sleep(max(0, 6 - (time.time() - t1))); mem = memory(app.pid); print("memory", mem)
k32 = C.WinDLL("kernel32"); ph = k32.OpenProcess(0x1000, False, app.pid)
def cpu():
    a = [C.c_ulonglong() for _ in range(4)]; k32.GetProcessTimes(W.HANDLE(ph), *map(C.byref, a)); return (a[2].value + a[3].value) / 1e7
c0 = cpu(); t0 = time.time()
click(bar, 130, 24); p0 = time.time(); time.sleep(2); click(bar, 130, 24); p1 = time.time(); time.sleep(2)
print(f"processor {100 * (cpu() - c0) / (time.time() - t0):.0f}% of one core")
if len(sys.argv) > 1 and sys.argv[1].endswith(".png"): shot(bar, sys.argv[1])
post(bar, REC_STOP); t = time.time(); want = t - t1 - (p1 - p0); code = app.wait(15); print(f"saved in {(time.time()-t)*1000:.0f} ms"); scene.terminate()
v = pictures(p, "mp4"); check("one finished video", code == 0 and len(v) == 1 and v[0].name.startswith("jabjor_"), [x.name for x in v])
i = probe(str(v[0])); vs = next(s for s in i["streams"] if s["codec_type"] == "video"); au = [s for s in i["streams"] if s["codec_type"] == "audio"]
dur = float(vs["duration"]); print("video", vs["codec_name"], vs["profile"], vs["width"], vs["height"], vs["avg_frame_rate"], "frames", vs["nb_read_frames"], "seconds", dur, "audio", [(a["codec_name"], a["duration"]) for a in au], "KB", int(i["format"]["size"]) // 1024)
check("size matches the area", (vs["width"], vs["height"]) == (640, 360))
check("frame rate is steady", abs(int(vs["nb_read_frames"]) / dur - 30) < 0.5)
check("pause is left out", abs(dur - want) < 0.35, f"{dur:.2f} s, expected {want:.2f}")
check("sound is as long as the picture", au and abs(float(au[0]["duration"]) - dur) < 0.15)
def px(x, y, at): return tuple(subprocess.run(["ffmpeg", "-v", "error", "-ss", str(at), "-i", str(v[0]), "-frames:v", "1", "-vf", f"scale=in_color_matrix=bt709:in_range=tv,format=rgb24,crop=2:2:{x}:{y}", "-f", "rawvideo", "-"], capture_output=True).stdout[:3])
a, b = px(100, 100, 1), px(500, 100, 1)
near = lambda c, w: len(c) == 3 and max(abs(c[k] - w[k]) for k in range(3)) <= 8
check("colours are right", near(a, (229, 56, 59)) and near(b, (30, 136, 229)), f"red {a} blue {b}")
def white(at): r = subprocess.run(["ffmpeg", "-v", "error", "-ss", f"{at:.2f}", "-i", str(v[0]), "-frames:v", "1", "-vf", "crop=88:88:176:176,format=gray", "-f", "rawvideo", "-"], capture_output=True).stdout; return sum(b > 200 for b in r)
rings = [white(clicked + d) for d in (-0.5, 0.05, 0.1, 0.15, 0.2, 0.6, 0.9, 1.2)]; check("a ring shows where the mouse is clicked", max(rings[1:5]) > 150 and rings[0] < 100 and min(rings[5:]) < 100, rings)  # the scene flashes white once, which may hit one of the last three
raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(v[0]), "-vf", "crop=2:2:100:100,format=gray", "-f", "rawvideo", "-"], capture_output=True).stdout
flash = next((n for n in range(0, len(raw), 4) if raw[n] > 220), None)
o = subprocess.run(["ffmpeg", "-hide_banner", "-i", str(v[0]), "-af", "highpass=f=900,lowpass=f=1100,silencedetect=n=-45dB:d=0.2", "-vn", "-f", "null", "-"], capture_output=True, text=True).stderr
ends = [float(x) for x in re.findall(r"silence_end: ([\d.]+)", o)]
if flash is not None:
    ft = flash / 4 / 30; near_end = min(ends, key=lambda e: abs(e - ft), default=None)
    check("sound matches the picture", near_end is not None and abs(near_end - ft) < 0.2, f"flash {ft:.2f} s, tone {near_end}")
else: check("flash was recorded", False)
print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); sys.exit(not ok)
