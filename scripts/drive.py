"""Drive the built programs through real Windows messages, for tests."""
import ctypes as C, ctypes.wintypes as W, json, os, subprocess, sys, time, pathlib
u = C.WinDLL("user32", use_last_error=True); k = C.WinDLL("kernel32"); psapi = C.WinDLL("psapi")
u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
u.FindWindowW.restype = W.HWND
u.PostMessageW.argtypes = u.SendMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
TRIGGER, REC_STOP = 0x8000 + 41, 0x8000 + 40
BIN = pathlib.Path(os.environ.get("JAB_BIN") or pathlib.Path(__file__).parent.parent / "dist")

# Upper left corner of the place on the desktop where the tests work. JAB_AT=1920,0 is a second screen, for when the first is in use.
AX, AY = map(int, os.environ.get("JAB_AT", "0,0").split(","))

def find(cls, wait=5.0):
    end = time.time() + wait
    while True:
        h = u.FindWindowW(cls, None)
        if h or time.time() > end: return h
        time.sleep(0.02)
def gone(cls, wait=5.0):
    end = time.time() + wait
    while u.FindWindowW(cls, None):
        if time.time() > end: return False
        time.sleep(0.02)
    return True
def post(h, m, w=0, l=0): u.PostMessageW(h, m, w, l)
def xy(x, y): return ((y & 0xFFFF) << 16) | (x & 0xFFFF)
def mouse_drag(h, a, b, steps=8):
    post(h, 0x200, 0, xy(*a)); post(h, 0x201, 1, xy(*a))
    for n in range(1, steps + 1):
        post(h, 0x200, 1, xy(*(a[i] + (b[i] - a[i]) * n // steps for i in (0, 1)))); time.sleep(0.01)
    post(h, 0x202, 0, xy(*b))
def image(h):
    """The area is chosen; the bar asks what to do with it. Enter takes the picture."""
    time.sleep(0.05); post(h, 0x100, 0x0D)
def click(h, x, y): mouse_drag(h, (x, y), (x, y), 1)
def key(vk, mods=()):
    for m in mods: u.keybd_event(m, 0, 0, 0)
    u.keybd_event(vk, 0, 1 if vk == 0x2C else 0, 0); time.sleep(0.03)
    u.keybd_event(vk, 0, 3 if vk == 0x2C else 2, 0)
    for m in reversed(mods): u.keybd_event(m, 0, 2, 0)
class MOUSE(C.Structure): _fields_ = [("type", W.DWORD), ("gap", W.DWORD), ("x", W.LONG), ("y", W.LONG), ("data", W.DWORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", C.c_void_p)]
def real_click(x, y):
    """Move and click in one piece, so a hand on the mouse cannot get in between."""
    vx, vy, vw, vh = (u.GetSystemMetrics(n) for n in (76, 77, 78, 79))
    ax, ay = ((x - vx) * 65536 + 32768) // vw, ((y - vy) * 65536 + 32768) // vh
    u.SendInput(3, (MOUSE * 3)(*(MOUSE(0, 0, ax, ay, 0, f | 0xC000, 0, None) for f in (1, 3, 5))), C.sizeof(MOUSE))
def awake():
    """Press a key that means nothing. Windows lets only a program with input of its own put a window over the one in use."""
    u.keybd_event(0xE8, 0, 0, 0); u.keybd_event(0xE8, 0, 2, 0); time.sleep(0.02)
def front(h, x, y, wait=5):
    """Put a window in front the way a person does, with a click at a harmless place in it. Some programs set Windows to refuse any other way.
    Nothing is clicked unless this window is really the one at that place."""
    if u.GetForegroundWindow() == h: return True
    on_top = u.GetWindowLongW(h, -20) & 8; p, old = W.POINT(int(x), int(y)), W.POINT(); u.ClientToScreen(h, C.byref(p)); u.GetCursorPos(C.byref(old))
    u.SetWindowPos(h, W.HWND(-1), 0, 0, 0, 0, 0x13); time.sleep(0.15)
    u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = W.HWND; u.GetAncestor.restype = W.HWND
    if u.GetAncestor(W.HWND(u.WindowFromPoint(p)), 2) == h: real_click(p.x, p.y)
    end = time.time() + wait
    while u.GetForegroundWindow() != h and time.time() < end: time.sleep(0.03)
    if not on_top: u.SetWindowPos(h, W.HWND(-2), 0, 0, 0, 0, 0x13)
    u.SetCursorPos(old.x, old.y); return u.GetForegroundWindow() == h
class PMC(C.Structure):
    _fields_ = [("cb", W.DWORD), ("pf", W.DWORD)] + [(n, C.c_size_t) for n in
        ("peak_ws", "ws", "a", "b", "c", "d", "pagefile", "peak_pagefile", "private")]
def memory(pid):
    h = k.OpenProcess(0x1000 | 0x10, False, pid); m = PMC(cb=C.sizeof(PMC))
    k.K32GetProcessMemoryInfo(W.HANDLE(h), C.byref(m), m.cb); k.CloseHandle(W.HANDLE(h))
    return {"working_set_mb": round(m.ws / 2**20, 1), "private_mb": round(m.private / 2**20, 1), "peak_mb": round(m.peak_ws / 2**20, 1)}
def home(path, **settings):
    p = pathlib.Path(path); (p / "pics").mkdir(parents=True, exist_ok=True)
    s = dict(folder=str(p / "pics"), open_editor=False, copy_to_clipboard=False, record_panel=False); s.update(settings)
    (p / "settings.json").write_text(json.dumps(s), encoding="utf-8")
    os.environ["JABJOR_HOME"] = str(p)
    return p
class RATE(C.Structure): _fields_ = [("flags", W.DWORD), ("rate", W.DWORD)]
k.CreateJobObjectW.restype = W.HANDLE; k.SetInformationJobObject.argtypes = [W.HANDLE, C.c_int, C.c_void_p, W.DWORD]; k.AssignProcessToJobObject.argtypes = [W.HANDLE, W.HANDLE]
def hold(app, percent):
    """Give one program at most this much of the PC, as on a busy one but without loading it. Returns a function that lets go."""
    job = k.CreateJobObjectW(None, None)
    def rate(flags, n): r = RATE(flags, n); assert k.SetInformationJobObject(job, 15, C.byref(r), 8), k.GetLastError()
    rate(5, int(percent * 100)); assert k.AssignProcessToJobObject(job, W.HANDLE(int(app._handle)))
    return lambda: rate(0, 0)
def first_picture(log):
    """Seconds between the start of the newest recording and its first picture, from the log."""
    import re
    return int(re.findall(r"first picture after (\d+) ms", log.read_text(encoding="utf-8"))[-1]) / 1000
def start(exe, *args): return subprocess.Popen([str(BIN / exe), *map(str, args)])
def pictures(p, ext="png"): return sorted((p / "pics").rglob("*." + ext))
def wait_new(p, n, ext="png", wait=5.0):
    end = time.time() + wait
    while len(pictures(p, ext)) < n and time.time() < end: time.sleep(0.02)
    return pictures(p, ext)
class Clipboard:
    """Keeps what the user has on the clipboard. Only text can be put back, so `usable` is false with anything else on it."""
    k.GlobalLock.restype = k.GlobalAlloc.restype = C.c_void_p; k.GlobalLock.argtypes = k.GlobalUnlock.argtypes = [C.c_void_p]; k.GlobalAlloc.argtypes = [W.UINT, C.c_size_t]
    u.GetClipboardData.restype = C.c_void_p; u.SetClipboardData.argtypes = [W.UINT, C.c_void_p]
    def __enter__(s): s.usable = u.CountClipboardFormats() == 0 or bool(u.IsClipboardFormatAvailable(13)); s.was = s.text(); return s
    def __exit__(s, *_):
        if s.usable: s.put(s.was)
    def text(s):
        for _ in range(50):
            if u.OpenClipboard(None): break
            time.sleep(0.02)
        h = u.GetClipboardData(13); t = C.wstring_at(k.GlobalLock(h)) if h else None
        if h: k.GlobalUnlock(h)
        u.CloseClipboard(); return t
    def file(s):
        shell = C.WinDLL("shell32"); u.OpenClipboard(None); h = u.GetClipboardData(15); b = C.create_unicode_buffer(500)
        if h: shell.DragQueryFileW(C.c_void_p(h), 0, b, 500)
        u.CloseClipboard(); return b.value
    def put(s, t):
        u.OpenClipboard(None); u.EmptyClipboard()
        if t is not None:
            b = t.encode("utf-16-le") + b"\0\0"; h = k.GlobalAlloc(2, len(b)); C.memmove(k.GlobalLock(h), b, len(b)); k.GlobalUnlock(h); u.SetClipboardData(13, h)
        u.CloseClipboard()
def size(png):
    b = open(png, "rb").read(24); return int.from_bytes(b[16:20], "big"), int.from_bytes(b[20:24], "big")
def shot(hwnd, out):
    """Picture of one window, taken from the window itself, so nothing else on screen is included."""
    import zlib, struct
    g = C.WinDLL("gdi32"); r = W.RECT(); u.GetClientRect(hwnd, C.byref(r)); w, h = r.right, r.bottom
    for f in (u.GetDC, g.CreateCompatibleDC, g.CreateCompatibleBitmap, g.SelectObject): f.restype = C.c_void_p
    s = C.c_void_p(u.GetDC(None)); d = C.c_void_p(g.CreateCompatibleDC(s)); b = C.c_void_p(g.CreateCompatibleBitmap(s, w, h))
    old = C.c_void_p(g.SelectObject(d, b)); u.PrintWindow(W.HWND(hwnd), d, 3); g.SelectObject(d, old)
    hdr = struct.pack("<IiiHHIIiiII", 40, w, -h, 1, 32, 0, 0, 0, 0, 0, 0) + b"\0" * 12
    buf = C.create_string_buffer(w * h * 4); g.GetDIBits(d, b, 0, h, buf, hdr, 0)
    g.DeleteObject(b); g.DeleteDC(d); u.ReleaseDC(None, s)
    raw = bytearray(w * h * 3); raw[0::3], raw[1::3], raw[2::3] = buf.raw[2::4], buf.raw[1::4], buf.raw[0::4]
    rows = b"".join(b"\0" + raw[y * w * 3:(y + 1) * w * 3] for y in range(h))
    ch = lambda t, x: struct.pack(">I", len(x)) + t + x + struct.pack(">I", zlib.crc32(t + x))
    open(out, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(rows, 1)) + ch(b"IEND", b""))
