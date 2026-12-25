"""How long the recorder needs before the first frame, for a small area and a whole monitor."""
import tempfile
from drive import *
p = home(tempfile.mkdtemp(), record_system_audio=False)
for r in ["200,200,640,360", "0,0,1920,1080"] * 3:
    a = start("jabjor-recorder.exe", "--rect", r); t = time.time(); b = find("jabjor.Recorder", 10); w = time.time() - t
    n = len((p / "log.txt").read_text().splitlines()) if (p / "log.txt").exists() else 0
    while time.time() - t < 12 and (not (p / "log.txt").exists() or len((p / "log.txt").read_text().splitlines()) == n): time.sleep(0.02)
    ready = time.time() - t; time.sleep(1); post(b, REC_STOP); a.wait(15)
    print(r, f"bar {w*1000:.0f} ms, recording {ready*1000:.0f} ms |", (p / "log.txt").read_text().splitlines()[-1].split("picture: ")[-1])
