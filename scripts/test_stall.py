"""Freezes the recorder for a while in the middle, as a busy PC does. It has to go on recording and still save."""
import sys, tempfile, shutil
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); nt = C.WinDLL("ntdll"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
if u.FindWindowW("jabjor.Recorder", None): sys.exit("A recording is already running")
p = home(tempfile.mkdtemp(prefix="jab-stall-"), record_fps=60, record_microphone=True); app = start("jabjor-recorder.exe", "--rect", "0,0,1920,1080"); h = find("jabjor.Recorder", 8)
time.sleep(3); x = W.HANDLE(k.OpenProcess(0x800, False, app.pid))
for s in (0.3, 1, 2, 5): nt.NtSuspendProcess(x); time.sleep(s); nt.NtResumeProcess(x); time.sleep(1.5)
a = memory(app.pid); time.sleep(4); print("memory", a, memory(app.pid)); t = time.time(); post(h, REC_STOP)
try: app.wait(15); check("stops and saves", True, f"{time.time()-t:.1f} s")
except subprocess.TimeoutExpired: check("stops and saves", False, "still stuck after 15 s"); app.kill(); app.wait()
v = pictures(p, "mp4"); i = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-of", "json", str(v[0])], capture_output=True, text=True).stdout or "{}").get("streams", []) if v else []
n = {s["codec_type"]: float(s["duration"]) for s in i}; print(v[0].name if v else None, n); check("nothing is missing at the end", len(n) == 2 and min(n.values()) > 19 and abs(n["video"] - n["audio"]) < 0.3)
log = p / "log.txt"; print(app.poll(), log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
