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


# A separate PipeWire graph in the guest UID's private runtime directory.
# The owner daemon and its sockets remain inaccessible. No hardware nodes.
def audio_graph(stack):
    env["DBUS_SESSION_BUS_ADDRESS"] = "unix:path=" + runtime + "/bus"
    start(stack, ["/usr/bin/dbus-daemon", "--session", "--nofork",
                  "--address=" + env["DBUS_SESSION_BUS_ADDRESS"]], "bus")
    start(stack, ["/usr/bin/pipewire"], "pipewire-0")
    start(stack, ["/usr/bin/wireplumber"])
    start(stack, ["/usr/bin/pipewire-pulse"], "pulse/native")
    def pactl(*args):
        subprocess.run(["/usr/bin/pactl", *args], env=env, stdin=subprocess.DEVNULL,
                       stdout=subprocess.DEVNULL, check=True, timeout=3)
    layout = "front-left,front-right,front-center,lfe,rear-left,rear-right,side-left,side-right"
    pactl("load-module", "module-null-sink", "sink_name=wd_game", "rate=48000",
          "channels=8", "channel_map=" + layout)
    pactl("load-module", "module-null-sink", "sink_name=wd_voice", "rate=48000",
          "channels=1", "channel_map=mono")
    pactl("load-module", "module-remap-source", "source_name=wd_mic",
          "master=wd_voice.monitor")
    pactl("set-default-sink", "wd_game")
    pactl("set-default-source", "wd_mic")
    env.update(PULSE_SINK="wd_game", PULSE_SOURCE="wd_mic")
    args = ["/usr/bin/pacat", "--raw", "--rate=48000", "--format=s16le",
            "--latency-msec=5"]
    capture = subprocess.Popen([*args, "--record", "--channels=8", "--channel-map=" + layout,
                                "--device=wd_game.monitor"],
                               env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
    stack.callback(stop, capture)
    mic = subprocess.Popen([*args, "--playback", "--channels=1", "--device=wd_voice"],
                           env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, bufsize=0)
    stack.callback(stop, mic)
    return capture.stdout, mic.stdin


output_lock = threading.Lock()


def record(kind, data):
    with output_lock:
        view = memoryview(kind + len(data).to_bytes(2, "big") + data)
        while view:
            view = view[os.write(1, view):]


def forward_audio(source):
    while len(block := source.read(1920)) == 1920:
        record(b"A", block)


def forward_input(channel, mic):

    try:
        for line in sys.stdin.buffer:
            if line.startswith(b"A ") and len(line) == 483:
                mic.write(bytes.fromhex(line[2:].decode("ascii")))
            else:
                channel.sendall(line)
    finally:
        try:
            channel.shutdown(socket.SHUT_WR)
        except OSError:
            pass


with socket.socket(socket.AF_UNIX) as server, ExitStack() as stack:
    capture, mic = audio_graph(stack)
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
        threading.Thread(target=forward_input, args=(channel, mic), daemon=True).start()
        threading.Thread(target=forward_audio, args=(capture,), daemon=True).start()
        while block := channel.recv(32768):
            record(b"V", block)
