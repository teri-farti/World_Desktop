"""Run in the dedicated seat's systemd namespace. Only this process inherits
the host pipes. Child processes use a clean, seat-local display environment.
"""
from contextlib import ExitStack
import os
import socket
import subprocess
import sys
import threading
import time

backend, width, height, fps, worker, app = sys.argv[1:]
if os.geteuid() == 0:
    raise PermissionError("guest UID required")
runtime = os.environ["XDG_RUNTIME_DIR"]
env = dict(HOME=runtime, XDG_RUNTIME_DIR=runtime, PATH="/usr/bin:/bin",
           LIBGL_ALWAYS_SOFTWARE="1", LANG="C.UTF-8")
os.chdir(runtime)


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=1)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def start(stack, command, ready_path=None):
    child = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                             stdout=sys.stderr)
    stack.callback(stop, child)
    if ready_path:
        end = time.monotonic() + 5
        while not os.path.exists(ready_path):
            if child.poll() is not None or time.monotonic() >= end:
                raise RuntimeError("seat startup failed")
            time.sleep(0.03)
    return child


def forward_input(channel):
    try:
        while chunk := os.read(0, 4096):
            channel.sendall(chunk)
    finally:
        try:
            channel.shutdown(socket.SHUT_WR)
        except OSError:
            pass


with socket.socket(socket.AF_UNIX) as server, ExitStack() as stack:
    server.bind("desktop.sock")
    server.listen(1)
    server.settimeout(8)
    command = ["/usr/bin/python3", "-I", "-c", worker, width, height, fps, app]
    if backend == "gamescope":
        start(stack, ["/usr/bin/gamescope", "--backend", "headless", "-w", width,
                      "-h", height, "-W", width, "-H", height, "-r", fps,
                      "--", *command])
    elif backend == "weston":
        start(stack, ["/usr/bin/weston", "--backend=headless", "--renderer=pixman",
                      "--socket=wayland-seat", "--no-config", "--idle-time=0",
                      "--width=" + width, "--height=" + height], "wayland-seat")
        env["WAYLAND_DISPLAY"] = "wayland-seat"
        # Both /tmp and the abstract Unix socket namespace are private.
        start(stack, ["/usr/bin/Xwayland", ":0", "-fullscreen", "-nolisten", "tcp",
                      "-noreset"], "/tmp/.X11-unix/X0")
        env["DISPLAY"] = ":0"
        start(stack, command)
    else:
        raise ValueError("unknown backend")
    channel, _ = server.accept()
    with channel:
        threading.Thread(target=forward_input, args=(channel,), daemon=True).start()
        while block := channel.recv(262144):
            view = memoryview(block)
            while view:
                view = view[os.write(1, view):]
