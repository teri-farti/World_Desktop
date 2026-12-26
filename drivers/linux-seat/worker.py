"""Inside the new Gamescope instance. Only the guest Xwayland display is used."""
import os
import socket
import subprocess
import sys
import threading
from Xlib import X, display
from Xlib.ext import xtest

width, height, fps, app = sys.argv[1:]
if not os.environ.get("DISPLAY", "").startswith(":"):
    raise PermissionError("local guest Xwayland required")
d = display.Display()
if not d.has_extension("XTEST"):
    raise RuntimeError("guest XTEST unavailable")
channel = socket.socket(socket.AF_UNIX)
channel.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], "desktop.sock"))

def inject():
    buttons = 0
    with channel.makefile("rb") as source:
        for record in source:
            words = record.split()
            if words[0] == b"K":
                code, pressed = map(int, words[1:])
                xtest.fake_input(d, X.KeyPress if pressed else X.KeyRelease, code)
            elif words[0] == b"M":
                dx, dy, mask = map(int, words[1:])
                if dx or dy:
                    pos = d.screen().root.query_pointer()
                    x = max(0, min(int(width)-1, pos.root_x + dx))
                    y = max(0, min(int(height)-1, pos.root_y + dy))
                    xtest.fake_input(d, X.MotionNotify, x=x, y=y)
                for bit, button in ((1,1),(2,3),(4,2),(8,8),(16,9)):
                    if (mask ^ buttons) & bit:
                        xtest.fake_input(d, X.ButtonPress if mask & bit else X.ButtonRelease, button)
                buttons = mask
            d.flush()

caps = f"video/x-raw,format=BGRA,width={width},height={height},framerate={fps}/1"
pipeline = ["/usr/bin/gst-launch-1.0", "-q", "ximagesrc", "use-damage=false", "!",
            "videoconvert", "!", "videoscale", "!", "videorate", "!", caps,
            "!", "fdsink", "fd=1", "sync=false"]
os.environ.pop("WAYLAND_DISPLAY", None)
with subprocess.Popen([app], stdin=subprocess.DEVNULL, stdout=sys.stderr) as game:
    with subprocess.Popen(pipeline, stdout=channel) as capture:
        try:
            reader = threading.Thread(target=inject, daemon=True)
            reader.start()
            while reader.is_alive() and game.poll() is None and capture.poll() is None:
                try:
                    game.wait(timeout=0.25)
                except subprocess.TimeoutExpired:
                    pass
        finally:
            capture.terminate()
            game.terminate()
