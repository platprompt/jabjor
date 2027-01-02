"""A small window with known colours. It flashes white and plays a quiet tone at the same moment."""
import sys, tkinter as tk, wave, struct, math, tempfile, os, winsound, ctypes
ctypes.WinDLL("user32").SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
delay, life = int(sys.argv[1]), int(sys.argv[2])
f = os.path.join(tempfile.mkdtemp(), "t.wav"); w = wave.open(f, "wb"); w.setparams((1, 2, 48000, 0, "NONE", ""))
w.writeframes(b"".join(struct.pack("<h", int(1300 * math.sin(2 * math.pi * 1000 * n / 48000))) for n in range(24000))); w.close()
r = tk.Tk(); r.overrideredirect(True); r.attributes("-topmost", True); r.geometry("640x360" + (sys.argv[3] if len(sys.argv) > 3 else "+200+200"))
c = tk.Canvas(r, width=640, height=360, highlightthickness=0); c.pack()
c.create_rectangle(0, 0, 320, 360, fill="#e5383b", width=0); c.create_rectangle(320, 0, 641, 360, fill="#1e88e5", width=0)
dot = c.create_rectangle(300, 300, 320, 320, fill="#00ff00", width=0)
def move(n=0): c.coords(dot, n % 600, 300, n % 600 + 20, 320); r.after(16, move, n + 4)
def flash():
    b = c.create_rectangle(0, 0, 641, 200, fill="#ffffff", width=0); r.update(); winsound.PlaySound(f, winsound.SND_FILENAME | winsound.SND_ASYNC)
    r.after(500, lambda: c.delete(b))
r.after(delay, flash); r.after(life, r.destroy); move(); r.mainloop()
