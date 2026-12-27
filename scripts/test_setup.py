"""Install, update and remove for real, for this Windows user, then leave nothing behind.
usage: test_setup.py [folder for pictures of the window]"""
import sys, tempfile, shutil, winreg
from drive import *
sys.stdout.reconfigure(encoding="utf-8"); ok = True
def check(name, cond, info=""):
    global ok; ok &= bool(cond); print("PASS" if cond else "FAIL", name, info)
SETUP = BIN / "release" / "jabjor-setup.exe"
KEY, RUN = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\jabjor", r"Software\Microsoft\Windows\CurrentVersion\Run"
def reg(key, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as x: return winreg.QueryValueEx(x, name)[0]
    except OSError: return None
if reg(KEY, "InstallLocation") or reg(RUN, "jabjor"): sys.exit("jabjor is installed here; this test would remove it")
for c in ("Capture", "Editor", "Recorder", "Setup"):
    if u.FindWindowW("jabjor." + c, None): sys.exit("jabjor is already running")
MENU = pathlib.Path(os.environ["APPDATA"], "Microsoft/Windows/Start Menu/Programs")
def links(): return sorted(x.name for x in MENU.glob("*.lnk") if x.name.lower().startswith("jabjor"))
top = pathlib.Path(tempfile.mkdtemp(prefix="jab-setup-")); p = home(top / "home"); d = top / "โฟลเดอร์ ทดสอบ" / "jabjor"
look = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
def quiet(*a): return subprocess.run([str(SETUP), "/quiet", *a], timeout=60).returncode
def names(): return sorted(x.name for x in d.iterdir()) if d.exists() else []
def wait(f, s=15):
    end = time.time() + s
    while not f() and time.time() < end: time.sleep(0.05)
    return f()
ALL = ["jabjor-editor.exe", "jabjor-recorder.exe", "jabjor-uninstall.exe", "jabjor.exe", "licenses.txt"]
def remove(*a):
    subprocess.run([str(d / "jabjor-uninstall.exe"), "/quiet", *a], timeout=60)
    return wait(lambda: not d.exists() and reg(KEY, "DisplayName") is None)
def press(h, x, y): k = u.GetDpiForWindow(h) / 96; click(h, int(x * k), int(y * k)); time.sleep(0.2)
def picture(h, name):
    if look: look.mkdir(exist_ok=True); shot(h, look / name)
try:
    t = time.time(); check("quiet install", quiet(f"/dir={d}", "/startup=1") == 0, f"{time.time() - t:.1f} s"); check("all files are there", names() == ALL, names())
    check("in the Windows app list", reg(KEY, "DisplayName") == "JabJor" and reg(KEY, "DisplayVersion") and reg(KEY, "InstallLocation") == str(d), (reg(KEY, "DisplayVersion"), reg(KEY, "EstimatedSize")))
    check("Start menu, with the editor by itself", links() == ["JabJor Editor.lnk", "JabJor.lnk"], links()); check("starts with Windows", reg(RUN, "jabjor") == f'"{d / "jabjor.exe"}" --background')
    check("nothing is started by a first quiet install", not u.FindWindowW("jabjor.Capture", None))
    (MENU / "JabJor.lnk").rename(MENU / "jabjor.lnk")  # as versions before 0.4 wrote it
    # Update while the tray program and the editor are open.
    a = subprocess.Popen([str(d / "jabjor.exe"), "--background"]); e = subprocess.Popen([str(d / "jabjor-editor.exe")])
    find("jabjor.Capture"); find("jabjor.Editor", 10); time.sleep(0.5)
    check("update closes what is open", quiet() == 0 and a.poll() is not None and e.poll() is not None)
    check("jabjor is running again", find("jabjor.Capture", 5)); check("the old spelling is gone", links() == ["JabJor Editor.lnk", "JabJor.lnk"], links()); check("same folder, same choices", names() == ALL and reg(RUN, "jabjor"))
    # Update in the middle of a recording.
    h = find("jabjor.Capture"); post(h, TRIGGER, 5); o = find("jabjor.Overlay", 5); time.sleep(2.5); post(o, 0x100, 0x0D); r = find("jabjor.Recorder", 8); wait(lambda: (p / "log.txt").exists() and "started" in (p / "log.txt").read_text(encoding="utf-8")); time.sleep(3)
    check("update during a recording works", r and quiet() == 0 and find("jabjor.Capture", 5)); v = pictures(p, "mp4")
    i = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", *map(str, v[:1])], capture_output=True, text=True).stdout.strip()
    check("and the video is saved and opens", len(v) == 1 and float(i or 0) > 1.5, i + " s")
    # An error message nobody answered must not stop an update.
    m = subprocess.Popen([str(d / "jabjor-recorder.exe")]); find("#32770", 5); time.sleep(0.5); check("update with a message left open", m.poll() is None and quiet() == 0 and wait(lambda: m.poll() is not None))
    # A file that is not jabjor's stays.
    (d / "mine.txt").write_text("x"); subprocess.run([str(d / "jabjor-uninstall.exe"), "/quiet"])
    check("removing closes jabjor and keeps other files", wait(lambda: names() == ["mine.txt"]) and wait(lambda: not reg(KEY, "DisplayName")), names())
    check("shortcut and startup are gone", not links() and not reg(RUN, "jabjor")); check("settings are kept", (p / "settings.json").exists())
    (d / "mine.txt").unlink(); d.rmdir()
    # The same through the window.
    s = subprocess.Popen([str(SETUP), f"/dir={d}"]); h = find("jabjor.Setup"); time.sleep(0.5); picture(h, "ask.png")
    press(h, 40, 331); picture(h, "ask-thai.png"); press(h, 40, 331)
    post(h, 0x100, 9); post(h, 0x100, 9); time.sleep(0.2); picture(h, "ask-focus.png")
    press(h, 410, 211); check("nothing is written before Install", names() == [])
    press(h, 366, 331); check("Install button", wait(lambda: names() == ALL and reg(KEY, "NoRepair") == 1)); check("jabjor starts", find("jabjor.Capture", 8)); time.sleep(0.4); picture(h, "done.png")
    check("startup switch was respected", reg(RUN, "jabjor") is None)
    post(h, 0x100, 13); check("Enter closes", wait(lambda: s.poll() == 0))
    s = subprocess.Popen([str(SETUP)]); h = find("jabjor.Setup"); time.sleep(0.5); picture(h, "again.png"); post(h, 0x100, 0x1B); check("Esc cancels, nothing changes", wait(lambda: s.poll() == 0) and names() == ALL)
    # A folder that nobody may write to, not even an administrator.
    shut = top / "shut" / "jabjor"; shut.mkdir(parents=True); subprocess.run(["icacls", str(shut), "/deny", "*S-1-1-0:(WD,AD)"], capture_output=True, check=True)
    try: (shut / "x").write_text("x"); sys.exit("the folder is not protected")
    except PermissionError: pass
    s = subprocess.Popen([str(SETUP), f"/dir={shut}"]); h = find("jabjor.Setup"); time.sleep(0.4); post(h, 0x100, 13); time.sleep(1); picture(h, "failed.png")
    check("a protected folder is refused and the installed copy left alone", names() == ALL and find("jabjor.Capture", 1) and not any(shut.iterdir()) and reg(KEY, "InstallLocation") == str(d)); post(h, 0x100, 0x1B); s.wait(5)
    subprocess.run(["icacls", str(shut), "/remove:d", "*S-1-1-0"], capture_output=True)
    subprocess.run([str(d / "jabjor-uninstall.exe")]); h = find("jabjor.Setup", 8); time.sleep(0.5); picture(h, "remove.png")
    press(h, 410, 152); press(h, 366, 331); check("Remove button", wait(lambda: not d.exists() and reg(KEY, "DisplayName") is None)); time.sleep(0.4); picture(h, "removed.png")
    check("settings are forgotten when asked", wait(lambda: not (p / "settings.json").exists(), 3)); check("pictures stay", (p / "pics").exists())
    post(h, 0x100, 13); check("window closes", gone("jabjor.Setup"))
finally:
    if h := u.FindWindowW("jabjor.Setup", None): post(h, 0x10)
    if at := reg(KEY, "InstallLocation"): d = pathlib.Path(at); print("cleaning up", d, remove())
    log = p / "log.txt"; print(log.read_text(encoding="utf-8") if log.exists() else "log empty")
    time.sleep(0.5); shutil.rmtree(top, ignore_errors=True)
sys.exit(not ok)
