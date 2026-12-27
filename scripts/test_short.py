"""Stopping at any moment, even before the first picture, still gives a video that opens."""
import tempfile, shutil
from concurrent.futures import ThreadPoolExecutor
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
if u.FindWindowW("jabjor.Recorder", None): sys.exit("A recording is already running")
p = home(tempfile.mkdtemp(prefix="jab-short-"), record_countdown=0); log = p / "log.txt"
def starts(): return log.read_text(encoding="utf-8").count("started") if log.exists() else 0
for n, (what, wait) in enumerate([("before it starts", None), ("as it starts", 0), ("just after", 0.03), ("0.1 s in", 0.1), ("paused at once", -1)]):
    was = starts(); app = start("jabjor-recorder.exe", "--rect", "200,200,640,360"); bar = find("jabjor.Recorder", 10)
    if wait is not None:
        while starts() == was and app.poll() is None: time.sleep(0.002)
        if wait < 0: click(bar, 130, 24); time.sleep(0.5)
        else: time.sleep(wait)
    post(bar, REC_STOP); end = time.time() + 20; box = None
    while app.poll() is None and time.time() < end and not box: box = u.FindWindowW("#32770", "jabjor"); time.sleep(0.02)
    if box: app.kill()
    v = pictures(p, "mp4"); d = 0
    if len(v) > n: d = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(v[-1])], capture_output=True, text=True).stdout.strip() or 0)
    good = not box and len(v) == n + 1 and 0.2 < d < 1.5 + first_picture(log); ok &= good; print("PASS" if good else "FAIL", "stopped", what, f"{d:.2f} s", "error message" if box else "", [x.name for x in v[-1:]])
print(log.read_text(encoding="utf-8")); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
