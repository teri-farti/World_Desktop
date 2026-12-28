# Linux displays and seats

![Linux](https://img.shields.io/badge/Linux-333333?style=flat&logo=linux&logoColor=white)
![Multi-Seat](https://img.shields.io/badge/Multi--Seat-00A896?style=flat)

The tablet and guest modes use separate paths.

* On the owner's Sway desktop, configure the tablet to create a headless output. The host uses [Sway IPC](https://manpages.debian.org/trixie/sway/sway-ipc.7.en.html) through SWAYSOCK, captures that named output with [grim](https://manpages.debian.org/trixie/grim/grim.1.en.html) and maps the named uinput pen with [map_to_output](https://manpages.debian.org/trixie/sway/sway-input.5.en.html). This requires Sway with create_output, custom modes and screencopy support. Removing the display disables its output. Tiled windows return to the original output using its current layout. Floating windows also restore their rectangle.
* For an isolated seat, reserve a dedicated, unprivileged user with a name beginning with `wd-seat-`, a nologin shell, a private primary group and no supplementary groups. Use one UID per active seat across all host processes. Keep the owner home, storage and other users' data inaccessible to that UID. The approved executable and its libraries must be readable from outside /home. Never grant the guest access to /dev/uinput.
* The host uses a transient system service in `worlddesktop.slice` with private user, device, temporary directory and network namespaces and a private runtime directory. Configure administrative authorization for the local host under site policy. Avoid granting arbitrary users the ability to launch unrestricted system services. The host embeds broker.py and worker.py in the Rust binary. There is no separate broker installation step.
* Install Python 3 with python-xlib in the system interpreter, GStreamer with ximagesrc, videoconvert, videorate and videoscale, Xwayland and Gamescope with the headless backend. The Rust API also supports Weston with a headless Pixman renderer and a private rootful Xwayland. The worker targets X11 apps on that seat. It forwards typed XTEST events and fixed-size BGRA frames. No global keyboard device is created.
* Install PipeWire, pipewire-pulse, WirePlumber, dbus-daemon and pulseaudio-utils (pactl and pacat) under /usr/bin. The broker starts a private graph in the seat runtime directory before launching applications. It exposes wd_game (7.1) and wd_mic (mono). See [audio setup and verification](../../docs/AUDIO.md).
* The guest uses software graphics with private devices and network disabled. GPU-dependent apps, native Wayland-only apps and online games may fail. Provisioning must return a complete frame before sharing can start. Do not treat compilation as verification of isolation.

The static service and environment examples are for sites maintaining their own external broker. The Rust transient service ignores them. Review the udev rule before installation. It is intended for a trusted host-side broker.
