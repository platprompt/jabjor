"""The whole path: Print Screen -> file, clipboard and editor; Shift+Print Screen -> video in the library."""
import sys, tempfile
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
for c in ("Capture", "Editor", "Recorder"):
    if u.FindWindowW("jabjor." + c, None): sys.exit("jabjor is already running")
u.GetClipboardData.restype = u.SetClipboardData.argtypes = None
u.GetClipboardData.restype = C.c_void_p; u.SetClipboardData.argtypes = [W.UINT, C.c_void_p]
k.GlobalLock.restype = k.GlobalAlloc.restype = C.c_void_p; k.GlobalLock.argtypes = k.GlobalUnlock.argtypes = [C.c_void_p]; k.GlobalAlloc.argtypes = [W.UINT, C.c_size_t]
# The user's clipboard is put back afterwards. Only plain text can be, so anything else skips this check.
fmts, f = [], 0
u.OpenClipboard(None)
while f := u.EnumClipboardFormats(f): fmts.append(f)
rich = {2, 8, 17, 14, 15} & set(fmts); text = None
if 13 in fmts and not rich: g = u.GetClipboardData(13); text = C.wstring_at(k.GlobalLock(g)); k.GlobalUnlock(g)
u.CloseClipboard(); clip = not rich
def restore():
    u.OpenClipboard(None); u.EmptyClipboard()
    if text is not None:
        b = C.create_unicode_buffer(text); n = C.sizeof(b); g = k.GlobalAlloc(2, n); C.memmove(k.GlobalLock(g), b, n); k.GlobalUnlock(g); u.SetClipboardData(13, g)
    u.CloseClipboard()
p = home(tempfile.mkdtemp(prefix="jab-flow-"), open_editor=True, copy_to_clipboard=clip, record_system_audio=False)
vx, vy = u.GetSystemMetrics(76), u.GetSystemMetrics(77)
app = start("jabjor.exe", "--background"); h = find("jabjor.Capture"); time.sleep(0.6)
try:
    key(0x2C); o = find("jabjor.Overlay", 3); time.sleep(0.2); t = time.time()
    mouse_drag(o, (300 - vx, 200 - vy), (900 - vx, 600 - vy)); image(o); f = wait_new(p, 1); e = find("jabjor.Editor", 8)
    while e and not u.IsWindowVisible(e) and time.time() - t < 8: time.sleep(0.01)
    check("picture opens in the editor", e and len(f) == 1, f"{(time.time()-t)*1000:.0f} ms after letting go of the mouse")
    if clip:
        time.sleep(0.3); png = u.RegisterClipboardFormatW("PNG")
        check("clipboard has the picture", u.IsClipboardFormatAvailable(8) and u.IsClipboardFormatAvailable(png)); restore()
    else: print("SKIP clipboard check: the clipboard holds something that cannot be put back")
    key(0x2C); o = find("jabjor.Overlay", 3); time.sleep(0.2); mouse_drag(o, (400 - vx, 300 - vy), (800 - vx, 500 - vy)); image(o); wait_new(p, 2); time.sleep(1)
    b = C.create_unicode_buffer(200); u.GetWindowTextW(e, b, 200); check("next picture reuses the same editor", pictures(p)[1].name in b.value, b.value)
    if clip: restore()
    post(h, TRIGGER, 5); o = find("jabjor.Overlay", 3); time.sleep(0.1); post(o, 0x100, 0x1B); gone("jabjor.Overlay")
    time.sleep(0.3); check("cancelling leaves no recorder behind", not u.FindWindowW("jabjor.Recorder", None))
    key(0x2C, (0x10,)); o = find("jabjor.Overlay", 3); time.sleep(2.5); post(o, 0x100, 0x0D)
    r = find("jabjor.Recorder", 8); check("Shift+PrintScreen starts recording", r); time.sleep(6)
    key(0x2C, (0x10,)); v = wait_new(p, 1, "mp4", 10); v = [x for x in v if x.name.startswith("jabjor_")] or (time.sleep(1), pictures(p, "mp4"))[1]
    check("the same key stops it", gone("jabjor.Recorder", 8) and v)
    i = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-count_frames", "-of", "json", str(pictures(p, "mp4")[0])], capture_output=True, text=True).stdout)["streams"][0]
    check("recording begins almost at once", float(i["duration"]) > 5.5, f"{float(i['duration']):.1f} s of about 6")
    check("whole monitor at a steady 30 fps", abs(int(i["nb_read_frames"]) / float(i["duration"]) - 30) < 0.5, (i["width"], i["height"], i["duration"]))
    print("capture memory", memory(app.pid))
finally:
    for c in ("Editor",):
        w = u.FindWindowW("jabjor." + c, None); w and post(w, 0x10)
    post(h, TRIGGER, 8); time.sleep(1); check("everything closes", app.poll() == 0 and gone("jabjor.Editor", 2))
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); sys.exit(not ok)
