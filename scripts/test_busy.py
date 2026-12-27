"""Starting on a busy PC loses nothing: picture and sound are kept while the video file is still being made."""
import sys, tempfile, re, shutil, itertools
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
if u.FindWindowW("jabjor.Recorder", None): sys.exit("A recording is already running")
class CD(C.Structure): _fields_ = [("kind", C.c_size_t), ("size", W.DWORD), ("data", C.c_void_p)]
KIND = int(re.search(r"COPYDATA_RECORD: usize = (\w+)", (pathlib.Path(__file__).parent.parent / "crates/core/src/lib.rs").read_text(encoding="utf-8"))[1], 0)
def give(h, *area): r = W.RECT(*area); c = CD(KIND, C.sizeof(r), C.cast(C.byref(r), C.c_void_p)); return u.SendMessageW(h, 0x4A, 0, C.addressof(c))
def out(*a): return subprocess.run(["ffmpeg", "-hide_banner", *map(str, a)], capture_output=True)
def ready(p): m = re.findall(r"file ready after (-?\d+) ms", (p / "log.txt").read_text(encoding="utf-8")); return int(m[-1]) / 1000

# Held to 2 % of the PC for the first three seconds, with no countdown to hide behind.
p = home(tempfile.mkdtemp(prefix="jab-busy-"))
scene = subprocess.Popen([sys.executable, str(pathlib.Path(__file__).parent / "scene.py"), "4300", "9000"]); time.sleep(1.2)
app = start("jabjor-recorder.exe", "--wait"); free = hold(app, 2); h = find("jabjor.Recorder", 15); time.sleep(1)
t = time.time(); give(h, 200, 200, 840, 560); time.sleep(3); free(); time.sleep(1.5); post(h, REC_STOP); real = time.time() - t; app.wait(30); scene.terminate()
first, late = first_picture(p / "log.txt"), ready(p); print(f"first picture after {first:.2f} s, file ready after {late:.2f} s")
v = str(pictures(p, "mp4")[0]); i = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-of", "json", v], capture_output=True, text=True).stdout)["streams"]
n = {s["codec_type"]: float(s["duration"]) for s in i}
check("the video is as long as the recording", abs(n["video"] - real) < 0.5 and abs(n["video"] - n["audio"]) < 0.15, f"{n} of {real:.2f} s")
raw = out("-i", v, "-vf", "crop=640:2:0:310,format=rgb24", "-f", "rawvideo", "-").stdout; row = 640 * 2 * 3
def dot(f): b = raw[f * row:f * row + 640 * 3]; g = [x for x in range(640) if b[x * 3 + 1] > 180 and b[x * 3] < 120 and b[x * 3 + 2] < 120]; return g[0] if g else None
early = [dot(f) for f in range(int(first * 30) + 2, int(late * 30))]
# Windows enforces the limit by stopping the whole program for up to 0.6 s at a time; nothing may freeze for longer than that.
still = [len(list(g)) for _, g in itertools.groupby(early)]
check("pictures from before the file was ready move", len(early) > 10 and max(still) <= 21, f"{len(still)} different in {len(early)}, longest still {max(still, default=0) / 30:.2f} s")
gray = out("-i", v, "-vf", "crop=2:2:100:100,format=gray", "-f", "rawvideo", "-").stdout; flash = next((f / 30 for f in range(len(gray) // 4) if gray[f * 4] > 220), None)
ends = [float(x) for x in re.findall(r"silence_end: ([\d.]+)", out("-i", v, "-af", "highpass=f=900,lowpass=f=1100,silencedetect=n=-45dB:d=0.2", "-vn", "-f", "null", "-").stderr.decode("utf-8", "replace"))]
tone = min(ends, key=lambda e: abs(e - (flash or 0)), default=None)
check("sound from then matches the picture", flash and tone and abs(tone - flash) < 0.2, f"flash {flash} s, tone {tone} s, file ready after {late:.2f} s"); shutil.rmtree(p, ignore_errors=True)

# With a countdown everything is ready when it ends; ending it early leaves nothing behind.
for cancel in (False, True):
    p = home(tempfile.mkdtemp(prefix="jab-busy-"), record_panel=True, record_countdown=3, record_system_audio=False)
    app = start("jabjor-recorder.exe", "--wait"); free = hold(app, 6); h = find("jabjor.Recorder", 15); time.sleep(0.5); give(h, 200, 200, 840, 560)
    q = find("jabjor.RecordPanel"); time.sleep(0.5); post(q, 0x100, 0x0D); check("countdown shows", find("jabjor.RecordCount"))
    time.sleep(1.5 if cancel else 5); free(); post(h, REC_STOP); code = app.wait(30); left = [f.name for f in (p / "pics").rglob("*") if f.is_file()]
    if cancel: check("cancelled during the countdown, nothing is left", code == 0 and not left, left)
    else: check("ready when the countdown ends", first_picture(p / "log.txt") < 0.1 and len(left) == 1, f"first picture after {first_picture(p / 'log.txt') * 1000:.0f} ms, file ready after {ready(p) * 1000:.0f} ms")
    shutil.rmtree(p, ignore_errors=True)
sys.exit(not ok)
