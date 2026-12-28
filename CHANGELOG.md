# World Desktop v1.1.0

## First launch and streaming

- Windows portable builds include the Visual C++ runtime, Rust library and standalone FFmpeg. The app can start from a different working directory, including paths with spaces and Cyrillic characters.
- First launch creates user settings and private storage for local state. Unknown settings versions are preserved.
- Open **Diagnostics** or run `wd-doctor` to check codecs, audio, virtual displays and controller support. Software video is available when hardware encoding is unavailable. Missing optional drivers only affect the features that need them.
- An idle Windows desktop can keep streaming without new frames. If DXGI cannot start, Windows Graphics Capture tries the same monitor. Closing a shared window stops its capture.
- Both on-screen triggers now send independent press and release events. The telemetry overlay and controller swap actions have clearer labels.

## Desktop and mobile

- The mint and dark green globe (build 4) appears on the dashboard, capture indicator, Windows executable, tray, shortcuts and installer, Linux desktop entries and AppImage, and Android launcher. Android uses a monochrome notification icon.
- Desktop layouts adapt to display scaling. Android requests notification and Bluetooth access at runtime.
- The README includes five screenshots from the Flutter app, including a local stream with stage timings.

## Installation

- **Windows x64** — choose the installer or extract the entire portable ZIP. Windows binaries are unsigned. Virtual display, audio and gamepad drivers are separate.
- **Linux amd64 and arm64** — choose the Debian package or make the AppImage executable. The AppImage uses the host's GTK and media libraries.
- **Android 11+** — choose the ARM64 APK for most devices or ARMv7 for compatible 32-bit devices. The AAB is for distribution. These builds use a new release signing key. An older LocalTest build cannot be upgraded in place. Save any needed data before uninstalling it.
- **Self-hosting** — the Linux amd64 signaling binary, systemd unit and Docker image are included. Check downloads against `SHA256SUMS`.

See the [runtime guide](https://github.com/teri-farti/World_Desktop/blob/v1.1.0/docs/RUNTIME.md) for platform requirements and current limitations.
