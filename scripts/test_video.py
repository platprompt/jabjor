"""usage: test_video.py <folder for screenshots>. Cutting a video in the editor, with a made-up clip."""
import sys, tempfile, shutil
sys.stdout.reconfigure(encoding="utf-8")
from drive import *
out = pathlib.Path(sys.argv[1]); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
def ff(*a): return subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, a)], capture_output=True)
def probe(f): return json.loads(subprocess.run(["ffprobe", "-v", "error", "-count_frames", "-show_streams", "-of", "json", str(f)], capture_output=True, text=True).stdout or '{"streams": []}')["streams"]
u.GetDlgCtrlID.argtypes = [W.HWND]
if u.FindWindowW("jabjor.Editor", None): sys.exit("The editor is already open; close it first")
p = home(tempfile.mkdtemp(prefix="jab-vid-")); d = p / "pics" / "2026-12"; d.mkdir(); v = d / "jabjor_20261225_210000_000.mp4"
# Ten seconds: red, green, blue, white, two seconds each and then black. Easy to tell what is left.
src = ";".join(f"color={c}:s=1280x720:r=30:d=2[c{n}]" for n, c in enumerate(["red", "lime", "blue", "white", "black"]))
r = ff("-filter_complex", src + ";[c0][c1][c2][c3][c4]concat=n=5[v];sine=f=440:r=48000:d=10[a]", "-map", "[v]", "-map", "[a]", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", v)
check("test clip made", v.exists(), r.stderr.decode()[:200]); original = v.read_bytes(); side = v.with_suffix(".json")
t = time.time(); app = start("jabjor-editor.exe", v); h = find("jabjor.Editor", 10)
while h and not u.IsWindowVisible(h): time.sleep(0.01)
check("editor opens a video", h, f"{(time.time()-t)*1000:.0f} ms")
r = W.RECT(); u.GetClientRect(h, C.byref(r)); S = u.GetDpiForWindow(h) / 96
fx, fw, fy = 56*S + 20*S, r.right - 252*S - 40*S, r.bottom - 32*S - 66*S + 24*S
def at(sec): return int(round(fx + fw * sec / 10)), int(fy)
def cuts(): time.sleep(0.15); return [[round(x / 1e7, 1) for x in c] for c in json.loads(side.read_text())] if side.exists() else []
def press(vk): post(h, 0x100, vk); time.sleep(0.05)
u.FindWindowExW.restype = W.HWND; u.FindWindowExW.argtypes = [W.HWND, W.HWND, W.LPCWSTR, W.LPCWSTR]
def screen(name):
    """What is on the video's part of the screen, taken from the screen because the video is drawn by the graphics card."""
    q = W.RECT(); s = u.FindWindowExW(h, None, "jabjor.Screen", None); u.GetWindowRect(s, C.byref(q)); f = out / name
    ff("-f", "gdigrab", "-offset_x", q.left, "-offset_y", q.top, "-video_size", f"{(q.right-q.left)//2*2}x{(q.bottom-q.top)//2*2}", "-i", "desktop", "-frames:v", 1, f)
    b = ff("-i", f, "-vf", "scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-").stdout; return tuple(b)
def near(c, w): return len(c) == 3 and max(abs(a - b) for a, b in zip(c, w)) < 60
def ends(files, n, wait=20):
    e = time.time() + wait
    while len(files()) < n and time.time() < e: time.sleep(0.05)
    return files()
try:
    u.SetForegroundWindow(h); time.sleep(1.8); shot(h, out / "video.png")
    s = u.FindWindowExW(h, None, "jabjor.Screen", None); check("the player is there", s and u.IsWindowVisible(s))
    c = screen("screen0.png"); check("shows the first picture", near(c, (255, 0, 0)), c)
    click(h, *at(5)); time.sleep(0.6); c = screen("screen1.png"); check("a click on the film strip goes there", near(c, (0, 0, 255)), c)
    mouse_drag(h, at(2), at(4)); time.sleep(0.4); shot(h, out / "video-chosen.png"); check("choosing alone changes nothing", cuts() == [])
    press(0x2E); check("Delete cuts it out", cuts() == [[2.0, 4.0]], cuts())
    press(0x24); press(0x20); time.sleep(2.9); press(0x20); time.sleep(0.3); shot(h, out / "video-cut.png"); c = screen("screen2.png")
    check("playing jumps over the cut", near(c, (0, 0, 255)), c)
    mouse_drag(h, at(0), at(8)); mouse_drag(h, at(8), at(9)); time.sleep(0.2); post(h, 0x100, 0x1B)
    n = len(pictures(p)); click(h, *at(7)); time.sleep(0.5); press(ord("F")); f = ends(lambda: pictures(p), n + 1); time.sleep(0.2)
    c = tuple(ff("-i", f[-1], "-vf", "scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-").stdout) if len(f) > n else (); check("F saves the frame in full size", len(f) == n + 1 and size(f[-1]) == (1280, 720) and near(c, (255, 255, 255)), c)
    with Clipboard() as clip:
        if clip.usable:
            clip.put(None); tmp = pathlib.Path(tempfile.gettempdir()) / "jabjor" / v.name; tmp.unlink(missing_ok=True)
            click(h, int(r.right - 34 * S), int(26 * S))
            e = time.time() + 30
            while not clip.file() and time.time() < e: time.sleep(0.2)
            got = clip.file(); check("Copy puts the cut video on the clipboard", got and pathlib.Path(got).name == v.name and got != str(v), got)
            if got:
                q = probe(got); vs = next(x for x in q if x["codec_type"] == "video"); au = next((x for x in q if x["codec_type"] == "audio"), {})
                check("eight seconds are left, with sound", vs["nb_read_frames"] == "240" and abs(float(au.get("duration", 0)) - 8) < 0.1, (vs["nb_read_frames"], au.get("duration")))
                hue = [tuple(ff("-ss", s, "-i", got, "-frames:v", 1, "-vf", "scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-").stdout) for s in (1.9, 2.1, 4.1)]
                check("red is followed by blue, then white", near(hue[0], (255, 0, 0)) and near(hue[1], (0, 0, 255)) and near(hue[2], (255, 255, 255)), hue)
        else: print("SKIP copy: something other than text is on the clipboard")
    g, short = out / "cut.gif", out / "cut.mp4"
    code = [subprocess.run([str(BIN / "jabjor-editor.exe"), "--export", str(v), str(x)]).returncode for x in (g, short)]
    q = probe(g)[0] if g.exists() else {}; check("GIF without the cut", code[0] == 0 and q.get("width") == 960 and abs(float(q["duration"]) - 8) < 0.1, (q.get("width"), q.get("nb_read_frames"), q.get("duration")))
    check("MP4 without the cut", code[1] == 0 and abs(float(probe(short)[0]["duration"]) - 8) < 0.05)
    # The Save button and its dialog, for both kinds. Real key presses go to the dialog, which is in front.
    def save(gif):
        name = str(out / ("saved.gif" if gif else "saved.mp4")); pathlib.Path(name).unlink(missing_ok=True); other = pathlib.Path(name).with_suffix(".mp4" if gif else ".gif"); other.unlink(missing_ok=True); u.SetForegroundWindow(h); click(h, int(r.right - 100 * S), int(26 * S))
        e = time.time() + 6; g = None
        while not g and time.time() < e: g = u.FindWindowW("#32770", "Save video as"); time.sleep(0.1)
        time.sleep(0.8); boxes = []; kids = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)(lambda x, _: boxes.append(x) or True); u.EnumChildWindows(W.HWND(g), kids, 0)
        c = C.create_unicode_buffer(60)
        if gif:
            # Real keys, as a person would: Tab goes to the list of kinds, Down picks the next one. Letters depend on the keyboard language.
            if u.GetForegroundWindow() != g: post(g, 0x111, 2); return "the dialog is not in front", False
            kind = [x for x in boxes if (u.GetClassNameW(W.HWND(x), c, 60), c.value)[1] == "ComboBox" and u.SendMessageW(x, 0x146, 0, 0) == 2][-1]; key(9)
            for _ in range(6):
                time.sleep(0.5)
                if u.SendMessageW(kind, 0x147, 0, 0) == 1: break
                key(0x28)
            else: post(g, 0x111, 2); return "GIF could not be chosen", False
        time.sleep(0.5); edit = [x for x in boxes if (u.GetClassNameW(W.HWND(x), c, 60), c.value)[1] == "Edit"][0]; b = C.create_unicode_buffer(400); u.SendMessageW(edit, 0xD, 400, C.addressof(b)); shown = b.value
        # Without an ending, so the dialog has to add the one that belongs to the chosen kind.
        u.SendMessageW(edit, 0xB1, 0, -1)
        for ch in name.rsplit(".", 1)[0]: u.SendMessageW(edit, 0x102, ord(ch), 1)
        time.sleep(0.4); u.SendMessageW(edit, 0xD, 400, C.addressof(b))
        if b.value.split(".")[0] != name.rsplit(".", 1)[0]: post(g, 0x111, 2); return b.value, False
        ok_button = [x for x in boxes if u.GetDlgCtrlID(W.HWND(x)) == 1 and (u.GetClassNameW(W.HWND(x), c, 60), c.value)[1] == "Button"][0]; post(ok_button, 0xF5); e = time.time() + 20; gone("#32770", 3)
        while not pathlib.Path(name).exists() and time.time() < e: time.sleep(0.1)
        return shown, pathlib.Path(name).exists() and not other.exists()
    for gif in (False, True): s = save(gif); check("Save writes " + ("a GIF" if gif else "an MP4"), s[1], s); time.sleep(0.5)
    check("the original video is untouched", v.read_bytes() == original)
    print("memory", memory(app.pid)); shot(h, out / "video-after.png")
finally:
    post(h, 0x10); t = time.time()
    while app.poll() is None and time.time() - t < 10: time.sleep(0.01)
    check("closing ends the process", app.poll() == 0 and time.time() - t < 3, f"{app.poll()} in {(time.time()-t)*1000:.0f} ms")
    if app.poll() is None: app.kill()
log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty"); shutil.rmtree(p, ignore_errors=True); sys.exit(not ok)
